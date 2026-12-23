use copilot_core::{
    BeatGridData, CamelotKey, CandidateTrack, FeedbackAction, SegmentLabel, TrackAnalysis,
    TrackMeta, TrackSegment, WaveformData,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::Path;
use thiserror::Error;

const INIT_SCHEMA_SQL: &str = include_str!("../../../docs/DATA_SCHEMA.sql");

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug, Clone)]
pub struct LibraryStats {
    pub total_tracks: i64,
    pub analyzed_tracks: i64,
    pub avg_bpm: Option<f64>,
    pub transitions_logged: i64,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        let conn = Connection::open(path)?;
        let store = Self { conn };
        store.init()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.init()?;
        Ok(store)
    }

    fn init(&self) -> Result<()> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;",
        )?;
        self.conn.execute_batch(INIT_SCHEMA_SQL)?;
        Ok(())
    }

    /// Returns `Some((track_id, needs_reindex))` if the track already exists in the DB.
    pub fn check_track_status(
        &self,
        path: &str,
        file_size: i64,
        mtime_epoch: i64,
    ) -> Result<Option<(i64, bool)>> {
        let row: Option<(i64, i64, i64, Option<i64>)> = self
            .conn
            .query_row(
                "SELECT t.id, t.file_size, t.mtime_epoch, a.track_id
                 FROM tracks t
                 LEFT JOIN track_analysis a ON a.track_id = t.id
                 WHERE t.path = ?1",
                params![path],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        Ok(row.map(|(id, old_size, old_mtime, analyzed)| {
            let dirty = old_size != file_size || old_mtime != mtime_epoch || analyzed.is_none();
            (id, dirty)
        }))
    }

    pub fn upsert_track(&self, meta: &TrackMeta) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO tracks (path, file_size, mtime_epoch, content_hash, title, artist, album, genre, duration_sec)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(path) DO UPDATE SET
               file_size = excluded.file_size,
               mtime_epoch = excluded.mtime_epoch,
               content_hash = COALESCE(excluded.content_hash, tracks.content_hash),
               title = COALESCE(excluded.title, tracks.title),
               artist = COALESCE(excluded.artist, tracks.artist),
               album = COALESCE(excluded.album, tracks.album),
               genre = COALESCE(excluded.genre, tracks.genre),
               duration_sec = COALESCE(excluded.duration_sec, tracks.duration_sec),
               updated_at = unixepoch()",
            params![
                meta.path,
                meta.file_size,
                meta.mtime_epoch,
                meta.content_hash,
                meta.title,
                meta.artist,
                meta.album,
                meta.genre,
                meta.duration_sec,
            ],
        )?;

        let id: i64 = self.conn.query_row(
            "SELECT id FROM tracks WHERE path = ?1",
            params![meta.path],
            |r| r.get(0),
        )?;
        Ok(id)
    }

    pub fn save_analysis(&self, analysis: &TrackAnalysis) -> Result<()> {
        let flags_json = serde_json::to_string(&analysis.flags)?;
        let beat_grid_json = serde_json::to_string(&analysis.beat_grid)?;
        let waveform_json = analysis
            .waveform
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let vibe_blob = encode_f32_vec(&analysis.vibe_vec);
        let camelot_str = analysis.camelot_key.map(|k| k.to_string());

        self.conn.execute(
            "INSERT INTO track_analysis (
                track_id, analyzer_version, bpm, bpm_confidence, musical_key, camelot_key,
                key_confidence, grid_stability, flags_json, beat_grid_json, waveform_json,
                energy_global, vibe_vec_blob, analyzed_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, unixepoch())
             ON CONFLICT(track_id) DO UPDATE SET
                analyzer_version = excluded.analyzer_version,
                bpm = excluded.bpm,
                bpm_confidence = excluded.bpm_confidence,
                musical_key = excluded.musical_key,
                camelot_key = excluded.camelot_key,
                key_confidence = excluded.key_confidence,
                grid_stability = excluded.grid_stability,
                flags_json = excluded.flags_json,
                beat_grid_json = excluded.beat_grid_json,
                waveform_json = excluded.waveform_json,
                energy_global = excluded.energy_global,
                vibe_vec_blob = excluded.vibe_vec_blob,
                analyzed_at = unixepoch()",
            params![
                analysis.track_id,
                analysis.analyzer_version,
                analysis.bpm,
                analysis.bpm_confidence,
                analysis.musical_key,
                camelot_str,
                analysis.key_confidence,
                analysis.grid_stability,
                flags_json,
                beat_grid_json,
                waveform_json,
                analysis.energy_global,
                vibe_blob,
            ],
        )?;
        Ok(())
    }

    pub fn save_segments(&mut self, track_id: i64, segments: &[TrackSegment]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM track_segments WHERE track_id = ?1",
            params![track_id],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO track_segments (track_id, label, start_sec, end_sec, bar_start, bar_end, energy_avg)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for seg in segments {
                stmt.execute(params![
                    track_id,
                    seg.label.as_str(),
                    seg.start_sec,
                    seg.end_sec,
                    seg.bar_start,
                    seg.bar_end,
                    seg.energy_avg,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_candidate(&self, track_id: i64) -> Result<Option<CandidateTrack>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.path, t.file_size, t.mtime_epoch, t.content_hash,
                    t.title, t.artist, t.album, t.genre, t.duration_sec,
                    a.analyzer_version, a.bpm, a.bpm_confidence, a.musical_key, a.camelot_key,
                    a.key_confidence, a.grid_stability, a.flags_json, a.beat_grid_json,
                    a.waveform_json, a.energy_global, a.vibe_vec_blob
             FROM tracks t
             JOIN track_analysis a ON a.track_id = t.id
             WHERE t.id = ?1",
        )?;

        let mut rows = stmt.query(params![track_id])?;
        if let Some(row) = rows.next()? {
            let mut cand = row_to_candidate(row)?;
            cand.segments = self.load_segments(track_id)?;
            Ok(Some(cand))
        } else {
            Ok(None)
        }
    }

    pub fn load_all_candidates(&self) -> Result<Vec<CandidateTrack>> {
        let mut seg_map: HashMap<i64, Vec<TrackSegment>> = HashMap::new();
        {
            let mut seg_stmt = self.conn.prepare(
                "SELECT track_id, label, start_sec, end_sec, bar_start, bar_end, energy_avg
                 FROM track_segments
                 ORDER BY track_id, start_sec",
            )?;
            let seg_rows = seg_stmt.query_map([], |r| {
                let label_s: String = r.get(1)?;
                Ok(TrackSegment {
                    track_id: r.get(0)?,
                    label: SegmentLabel::from_str_lossy(&label_s),
                    start_sec: r.get(2)?,
                    end_sec: r.get(3)?,
                    bar_start: r.get(4)?,
                    bar_end: r.get(5)?,
                    energy_avg: r.get::<_, Option<f64>>(6)?.unwrap_or(0.0) as f32,
                })
            })?;
            for s in seg_rows {
                let seg = s?;
                seg_map.entry(seg.track_id).or_default().push(seg);
            }
        }

        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.path, t.file_size, t.mtime_epoch, t.content_hash,
                    t.title, t.artist, t.album, t.genre, t.duration_sec,
                    a.analyzer_version, a.bpm, a.bpm_confidence, a.musical_key, a.camelot_key,
                    a.key_confidence, a.grid_stability, a.flags_json, a.beat_grid_json,
                    a.waveform_json, a.energy_global, a.vibe_vec_blob
             FROM tracks t
             JOIN track_analysis a ON a.track_id = t.id
             ORDER BY t.id",
        )?;

        let mut out = Vec::new();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut cand = row_to_candidate(row)?;
            if let Some(segs) = seg_map.remove(&cand.meta.id) {
                cand.segments = segs;
            }
            out.push(cand);
        }
        Ok(out)
    }

    pub fn load_segments(&self, track_id: i64) -> Result<Vec<TrackSegment>> {
        let mut stmt = self.conn.prepare(
            "SELECT track_id, label, start_sec, end_sec, bar_start, bar_end, energy_avg
             FROM track_segments
             WHERE track_id = ?1
             ORDER BY start_sec",
        )?;
        let rows = stmt.query_map(params![track_id], |r| {
            let label_s: String = r.get(1)?;
            Ok(TrackSegment {
                track_id: r.get(0)?,
                label: SegmentLabel::from_str_lossy(&label_s),
                start_sec: r.get(2)?,
                end_sec: r.get(3)?,
                bar_start: r.get(4)?,
                bar_end: r.get(5)?,
                energy_avg: r.get::<_, Option<f64>>(6)?.unwrap_or(0.0) as f32,
            })
        })?;
        let mut segs = Vec::new();
        for s in rows {
            segs.push(s?);
        }
        Ok(segs)
    }

    pub fn record_feedback(
        &self,
        session_id: Option<i64>,
        from_track_id: i64,
        suggested_id: i64,
        action: FeedbackAction,
        score_at_time: Option<f32>,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO user_feedback (session_id, from_track_id, suggested_id, action, score_at_time)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session_id, from_track_id, suggested_id, action.as_str(), score_at_time],
        )?;
        Ok(())
    }

    pub fn record_transition(
        &self,
        session_id: Option<i64>,
        from_track_id: i64,
        to_track_id: i64,
        recipe_bars: Option<u32>,
        recipe_kind: Option<&str>,
        rating: Option<i32>,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO transition_history (session_id, from_track_id, to_track_id, recipe_bars, recipe_kind, rating)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![session_id, from_track_id, to_track_id, recipe_bars, recipe_kind, rating],
        )?;
        Ok(())
    }

    /// Computes per-candidate context bias from past transitions and user feedback.
    pub fn history_bias_for(&self, from_track_id: i64) -> Result<HashMap<i64, f32>> {
        let mut bias: HashMap<i64, f32> = HashMap::new();

        {
            let mut stmt = self.conn.prepare(
                "SELECT to_track_id, AVG(COALESCE(rating, 1))
                 FROM transition_history
                 WHERE from_track_id = ?1
                 GROUP BY to_track_id",
            )?;
            let rows = stmt.query_map(params![from_track_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))
            })?;
            for row in rows {
                let (to_id, avg_rating) = row?;
                *bias.entry(to_id).or_default() += (avg_rating as f32) * 20.0;
            }
        }

        {
            let mut stmt = self.conn.prepare(
                "SELECT suggested_id, action
                 FROM user_feedback
                 WHERE from_track_id = ?1",
            )?;
            let rows = stmt.query_map(params![from_track_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (sug_id, action) = row?;
                let delta = match action.as_str() {
                    "accepted" => 12.0,
                    "dismissed" => -18.0,
                    "skipped" => -8.0,
                    _ => 0.0,
                };
                *bias.entry(sug_id).or_default() += delta;
            }
        }

        for val in bias.values_mut() {
            *val = val.clamp(-50.0, 50.0);
        }
        Ok(bias)
    }

    pub fn stats(&self) -> Result<LibraryStats> {
        let total_tracks: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))?;
        let analyzed_tracks: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM track_analysis", [], |r| r.get(0))?;
        let avg_bpm: Option<f64> = self.conn.query_row(
            "SELECT AVG(bpm) FROM track_analysis WHERE bpm > 0",
            [],
            |r| r.get(0),
        )?;
        let transitions_logged: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM transition_history", [], |r| r.get(0))?;

        Ok(LibraryStats {
            total_tracks,
            analyzed_tracks,
            avg_bpm,
            transitions_logged,
        })
    }
}

fn row_to_candidate(row: &rusqlite::Row<'_>) -> Result<CandidateTrack> {
    let track_id: i64 = row.get(0)?;
    let meta = TrackMeta {
        id: track_id,
        path: row.get(1)?,
        file_size: row.get(2)?,
        mtime_epoch: row.get(3)?,
        content_hash: row.get(4)?,
        title: row.get(5)?,
        artist: row.get(6)?,
        album: row.get(7)?,
        genre: row.get(8)?,
        duration_sec: row.get(9)?,
    };

    let camelot_raw: Option<String> = row.get(14)?;
    let camelot_key = camelot_raw.and_then(|s| s.parse::<CamelotKey>().ok());

    let flags_json: String = row.get(17)?;
    let flags: Vec<String> = serde_json::from_str(&flags_json).unwrap_or_default();

    let beat_grid_json: Option<String> = row.get(18)?;
    let beat_grid: BeatGridData = beat_grid_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();

    let waveform_json: Option<String> = row.get(19)?;
    let waveform: Option<WaveformData> = waveform_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());

    let energy_global = row.get::<_, Option<f64>>(20)?.unwrap_or(0.5) as f32;
    let vibe_blob: Option<Vec<u8>> = row.get(21)?;
    let vibe_vec = vibe_blob.map(|b| decode_f32_vec(&b)).unwrap_or_default();

    let analysis = TrackAnalysis {
        track_id,
        analyzer_version: row.get(10)?,
        bpm: row.get::<_, Option<f64>>(11)?.map(|v| v as f32),
        bpm_confidence: row.get::<_, Option<f64>>(12)?.map(|v| v as f32),
        musical_key: row.get(13)?,
        camelot_key,
        key_confidence: row.get::<_, Option<f64>>(15)?.map(|v| v as f32),
        grid_stability: row.get::<_, Option<f64>>(16)?.map(|v| v as f32),
        flags,
        beat_grid,
        waveform,
        energy_global,
        vibe_vec,
    };

    Ok(CandidateTrack {
        meta,
        analysis,
        segments: Vec::new(),
    })
}

fn encode_f32_vec(v: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(v.len() * 4);
    for &x in v {
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    bytes
}

fn decode_f32_vec(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&c| f32::from_le_bytes(c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use copilot_core::CamelotMode;

    #[test]
    fn roundtrip_track_analysis_and_feedback() {
        let mut store = Store::open_in_memory().unwrap();
        let t1 = store
            .upsert_track(&TrackMeta {
                id: 0,
                path: "/music/a.wav".into(),
                file_size: 1234,
                mtime_epoch: 100,
                content_hash: None,
                title: Some("Alpha".into()),
                artist: Some("DJ A".into()),
                album: None,
                genre: None,
                duration_sec: Some(210.0),
            })
            .unwrap();
        let t2 = store
            .upsert_track(&TrackMeta {
                id: 0,
                path: "/music/b.wav".into(),
                file_size: 2345,
                mtime_epoch: 200,
                content_hash: None,
                title: Some("Beta".into()),
                artist: Some("DJ B".into()),
                album: None,
                genre: None,
                duration_sec: Some(220.0),
            })
            .unwrap();

        store
            .save_analysis(&TrackAnalysis {
                track_id: t1,
                analyzer_version: "stratum-dsp-2.2.0".into(),
                bpm: Some(126.0),
                bpm_confidence: Some(0.95),
                musical_key: Some("A minor".into()),
                camelot_key: CamelotKey::new(8, CamelotMode::A),
                key_confidence: Some(0.9),
                grid_stability: Some(0.92),
                flags: vec![],
                beat_grid: BeatGridData {
                    beats: vec![0.0, 0.476],
                    downbeats: vec![0.0, 1.904],
                    bars: vec![0.0, 1.904],
                },
                waveform: None,
                energy_global: 0.65,
                vibe_vec: vec![0.65, 0.4, 0.3, 0.2],
            })
            .unwrap();

        store
            .save_segments(
                t1,
                &[TrackSegment {
                    track_id: t1,
                    label: SegmentLabel::Intro,
                    start_sec: 0.0,
                    end_sec: 30.0,
                    bar_start: Some(0),
                    bar_end: Some(16),
                    energy_avg: 0.4,
                }],
            )
            .unwrap();

        store
            .record_feedback(None, t1, t2, FeedbackAction::Accepted, Some(88.5))
            .unwrap();
        let bias = store.history_bias_for(t1).unwrap();
        assert!(bias.get(&t2).copied().unwrap_or(0.0) > 0.0);

        let loaded = store.load_candidate(t1).unwrap().unwrap();
        assert_eq!(
            loaded.analysis.camelot_key,
            CamelotKey::new(8, CamelotMode::A)
        );
        assert_eq!(loaded.segments.len(), 1);
        assert_eq!(loaded.analysis.vibe_vec.len(), 4);
    }
}
