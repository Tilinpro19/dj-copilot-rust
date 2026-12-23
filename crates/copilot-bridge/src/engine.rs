use copilot_core::{
    CandidateTrack, DeckState, DownbeatCountdown, EnergyMode, FeedbackAction, Recommendation,
    RecommendationContext, compute_downbeat_countdown, recommend_top_k,
};
use copilot_store::{Store, StoreError};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Instant;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("store error: {0}")]
    Store(#[from] StoreError),
    #[error("track {0} not found in library cache")]
    TrackNotFound(i64),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, BridgeError>;

#[derive(Debug, Clone, Serialize)]
pub struct TrackSummary {
    pub id: i64,
    pub display_name: String,
    pub path: String,
    pub bpm: Option<f32>,
    pub camelot_key: Option<String>,
    pub energy_global: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopilotSnapshot {
    pub master_deck: Option<DeckState>,
    pub master_name: Option<String>,
    pub energy_mode: EnergyMode,
    pub open_format: bool,
    pub countdown: Option<DownbeatCountdown>,
    pub recommendations: Vec<Recommendation>,
    pub compute_time_ms: f64,
    pub library_size: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FeedbackRequest {
    pub from_track_id: i64,
    pub suggested_id: i64,
    pub action: FeedbackAction,
    pub score_at_time: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransitionRequest {
    pub from_track_id: i64,
    pub to_track_id: i64,
    pub recipe_bars: Option<u32>,
    pub recipe_kind: Option<String>,
    pub rating: Option<i32>,
}

/// Stateful, in-memory DJ Copilot engine suitable for direct embedding in openDJ
/// or serving over the local HTTP bridge.
pub struct CopilotEngine {
    store: Store,
    candidates: Vec<CandidateTrack>,
    index_by_id: HashMap<i64, usize>,
    index_by_path: HashMap<String, i64>,
    played_track_ids: HashSet<i64>,
    energy_mode: EnergyMode,
    open_format: bool,
    top_k: usize,
    last_deck: Option<DeckState>,
    cached_master_id: Option<i64>,
    cached_recs: Vec<Recommendation>,
}

impl CopilotEngine {
    pub fn new(store: Store) -> Result<Self> {
        let mut engine = Self {
            store,
            candidates: Vec::new(),
            index_by_id: HashMap::new(),
            index_by_path: HashMap::new(),
            played_track_ids: HashSet::new(),
            energy_mode: EnergyMode::Hold,
            open_format: false,
            top_k: 3,
            last_deck: None,
            cached_master_id: None,
            cached_recs: Vec::new(),
        };
        engine.reload_library()?;
        Ok(engine)
    }

    pub fn reload_library(&mut self) -> Result<usize> {
        self.candidates = self.store.load_all_candidates()?;
        self.index_by_id.clear();
        self.index_by_path.clear();
        for (i, c) in self.candidates.iter().enumerate() {
            self.index_by_id.insert(c.meta.id, i);
            self.index_by_path.insert(c.meta.path.clone(), c.meta.id);
        }
        self.cached_master_id = None;
        Ok(self.candidates.len())
    }

    /// Resolves a track's database ID from its filesystem path in O(1).
    pub fn track_id_by_path(&self, path: &str) -> Option<i64> {
        self.index_by_path.get(path).copied()
    }

    pub fn library_size(&self) -> usize {
        self.candidates.len()
    }

    pub fn list_tracks(&self) -> Vec<TrackSummary> {
        self.candidates
            .iter()
            .map(|c| TrackSummary {
                id: c.meta.id,
                display_name: c.meta.display_name(),
                path: c.meta.path.clone(),
                bpm: c.analysis.bpm,
                camelot_key: c.analysis.camelot_key.map(|k| k.to_string()),
                energy_global: c.analysis.energy_global,
            })
            .collect()
    }

    pub fn set_energy_mode(&mut self, mode: EnergyMode) {
        if self.energy_mode != mode {
            self.energy_mode = mode;
            self.cached_master_id = None;
        }
    }

    pub fn set_open_format(&mut self, open_format: bool) {
        if self.open_format != open_format {
            self.open_format = open_format;
            self.cached_master_id = None;
        }
    }

    pub fn set_top_k(&mut self, k: usize) {
        let k = k.max(1);
        if self.top_k != k {
            self.top_k = k;
            self.cached_master_id = None;
        }
    }

    pub fn record_feedback(&mut self, req: FeedbackRequest) -> Result<()> {
        self.store.record_feedback(
            None,
            req.from_track_id,
            req.suggested_id,
            req.action,
            req.score_at_time,
        )?;
        self.cached_master_id = None;
        Ok(())
    }

    pub fn record_transition(&mut self, req: TransitionRequest) -> Result<()> {
        self.store.record_transition(
            None,
            req.from_track_id,
            req.to_track_id,
            req.recipe_bars,
            req.recipe_kind.as_deref(),
            req.rating,
        )?;
        self.played_track_ids.insert(req.from_track_id);
        self.cached_master_id = None;
        Ok(())
    }

    /// Updates the master deck state and returns a fresh snapshot with countdown + Top K.
    /// Recommendations are cached per master track until the track, mode, or feedback changes,
    /// while the downbeat countdown is recalculated on every tick in microseconds.
    pub fn update_deck_state(&mut self, deck: DeckState) -> Result<CopilotSnapshot> {
        let t0 = Instant::now();
        let &idx = self
            .index_by_id
            .get(&deck.track_id)
            .ok_or(BridgeError::TrackNotFound(deck.track_id))?;

        self.played_track_ids.insert(deck.track_id);

        if self.cached_master_id != Some(deck.track_id) {
            let from = &self.candidates[idx];
            let history_bias = self.store.history_bias_for(deck.track_id)?;
            let ctx = RecommendationContext {
                energy_mode: self.energy_mode,
                played_track_ids: self.played_track_ids.clone(),
                history_bias,
                open_format: self.open_format,
                ..Default::default()
            };
            self.cached_recs = recommend_top_k(from, &self.candidates, &ctx, self.top_k);
            self.cached_master_id = Some(deck.track_id);
        }

        let master = &self.candidates[idx];
        let bpm = if deck.bpm_current > 1.0 {
            deck.bpm_current
        } else {
            master.analysis.bpm.unwrap_or(120.0)
        };
        let countdown =
            compute_downbeat_countdown(&master.analysis.beat_grid, deck.position_sec, bpm);
        let master_name = Some(master.meta.display_name());
        self.last_deck = Some(deck.clone());

        Ok(CopilotSnapshot {
            master_deck: Some(deck),
            master_name,
            energy_mode: self.energy_mode,
            open_format: self.open_format,
            countdown,
            recommendations: self.cached_recs.clone(),
            compute_time_ms: t0.elapsed().as_secs_f64() * 1000.0,
            library_size: self.candidates.len(),
        })
    }

    pub fn current_snapshot(&self) -> CopilotSnapshot {
        let master_name = self.last_deck.as_ref().and_then(|d| {
            self.index_by_id
                .get(&d.track_id)
                .map(|&i| self.candidates[i].meta.display_name())
        });
        let countdown = self.last_deck.as_ref().and_then(|d| {
            let &idx = self.index_by_id.get(&d.track_id)?;
            let master = &self.candidates[idx];
            let bpm = if d.bpm_current > 1.0 {
                d.bpm_current
            } else {
                master.analysis.bpm.unwrap_or(120.0)
            };
            compute_downbeat_countdown(&master.analysis.beat_grid, d.position_sec, bpm)
        });

        CopilotSnapshot {
            master_deck: self.last_deck.clone(),
            master_name,
            energy_mode: self.energy_mode,
            open_format: self.open_format,
            countdown,
            recommendations: self.cached_recs.clone(),
            compute_time_ms: 0.0,
            library_size: self.candidates.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use copilot_core::{BeatGridData, CamelotKey, CamelotMode, TrackAnalysis, TrackMeta};

    fn seed_store() -> Store {
        let store = Store::open_in_memory().unwrap();
        let tracks = [
            (1, "Track One", 124.0, (8, CamelotMode::A), 0.50),
            (2, "Track Two", 125.0, (9, CamelotMode::A), 0.65),
            (3, "Track Three", 126.0, (8, CamelotMode::B), 0.72),
        ];
        for (i, title, bpm, key, energy) in tracks {
            let id = store
                .upsert_track(&TrackMeta {
                    id: 0,
                    path: format!("/music/{i}.wav"),
                    file_size: 1000,
                    mtime_epoch: 10,
                    content_hash: None,
                    title: Some(title.into()),
                    artist: Some("DJ".into()),
                    album: None,
                    genre: None,
                    duration_sec: Some(240.0),
                })
                .unwrap();
            store
                .save_analysis(&TrackAnalysis {
                    track_id: id,
                    analyzer_version: "test".into(),
                    bpm: Some(bpm),
                    bpm_confidence: Some(0.95),
                    musical_key: None,
                    camelot_key: CamelotKey::new(key.0, key.1),
                    key_confidence: Some(0.9),
                    grid_stability: Some(0.95),
                    flags: vec![],
                    beat_grid: BeatGridData {
                        beats: vec![0.0, 0.48, 0.96, 1.44, 1.92],
                        downbeats: vec![0.0, 1.92, 3.84, 5.76],
                        bars: vec![0.0, 1.92, 3.84, 5.76],
                    },
                    waveform: None,
                    energy_global: energy,
                    vibe_vec: vec![energy, 0.5, 0.3, 0.2],
                })
                .unwrap();
        }
        store
    }

    #[test]
    fn updates_deck_state_and_returns_countdown_and_top_recs() {
        let mut engine = CopilotEngine::new(seed_store()).unwrap();
        engine.set_energy_mode(EnergyMode::Build);

        let snap = engine
            .update_deck_state(DeckState {
                deck_id: 1,
                track_id: 1,
                position_sec: 2.40,
                bpm_current: 124.0,
                key_camelot: CamelotKey::new(8, CamelotMode::A),
                next_downbeat_sec: None,
                bars_remaining_to_outro: Some(16),
                is_playing: true,
            })
            .unwrap();

        assert_eq!(snap.recommendations.len(), 2);
        assert!(snap.countdown.is_some());
        let cd = snap.countdown.unwrap();
        assert!((cd.next_downbeat_sec - 3.84).abs() < 1e-3);
        assert!(snap.compute_time_ms < 5.0);
        assert_eq!(engine.track_id_by_path("/music/1.wav"), Some(1));
        assert_eq!(engine.track_id_by_path("/music/missing.wav"), None);
    }
}
