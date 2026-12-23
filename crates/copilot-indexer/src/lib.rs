use copilot_core::{
    BeatGridData, CamelotKey, SegmentLabel, TrackAnalysis, TrackMeta, TrackSegment, WaveformData,
};
use copilot_store::{Store, StoreError};
use rayon::ThreadPoolBuilder;
use rayon::prelude::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use stratum_dsp::{AnalysisConfig, AnalysisError, Key, analyze_audio, decode_file, waveform_overview};
use thiserror::Error;
use walkdir::WalkDir;

pub const ANALYZER_VERSION: &str = "stratum-dsp-2.2.0";
const WAVEFORM_POINTS: usize = 256;
const SUPPORTED_EXTS: &[&str] = &["mp3", "flac", "wav", "m4a", "aac", "ogg", "aiff", "aif"];

#[derive(Debug, Error)]
pub enum IndexerError {
    #[error("store error: {0}")]
    Store(#[from] StoreError),
    #[error("audio analysis error: {0}")]
    Analysis(#[from] AnalysisError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("thread pool error: {0}")]
    ThreadPool(String),
}

pub type Result<T> = std::result::Result<T, IndexerError>;

#[derive(Debug, Clone, Default)]
pub struct IndexSummary {
    pub scanned: usize,
    pub analyzed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub errors: Vec<(PathBuf, String)>,
}

#[derive(Debug, Clone)]
pub struct AnalyzedTrackPayload {
    pub meta: TrackMeta,
    pub analysis: TrackAnalysis,
    pub segments: Vec<TrackSegment>,
}

fn is_supported_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| SUPPORTED_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn file_stat(path: &Path) -> std::io::Result<(i64, i64)> {
    let md = std::fs::metadata(path)?;
    let size = md.len() as i64;
    let mtime = md
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    Ok((size, mtime))
}

fn parse_filename_artist_title(path: &Path) -> (Option<String>, Option<String>) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .trim();
    if let Some((artist, title)) = stem.split_once(" - ") {
        (
            Some(artist.trim().to_string()),
            Some(title.trim().to_string()),
        )
    } else if !stem.is_empty() {
        (None, Some(stem.to_string()))
    } else {
        (None, None)
    }
}

fn map_stratum_key(key: Key) -> (String, Option<CamelotKey>) {
    let (pc, is_major) = match key {
        Key::Major(pc) => (pc as u8, true),
        Key::Minor(pc) => (pc as u8, false),
    };
    let camelot = CamelotKey::from_pitch_class(pc, is_major);
    (key.name().to_string(), camelot)
}

/// Computes global energy (0..=1) and a compact normalized 8-dim acoustic "vibe" vector.
fn compute_vibe_features(wf: &WaveformData, bpm: f32) -> (f32, Vec<f32>) {
    let n = wf.rms.len().max(1) as f32;
    let mean = |v: &[f32]| -> f32 {
        if v.is_empty() {
            0.0
        } else {
            v.iter().copied().sum::<f32>() / n
        }
    };

    let rms_mean = mean(&wf.rms);
    let peak_mean = mean(&wf.peak);
    let low_mean = mean(&wf.low);
    let mid_mean = mean(&wf.mid);
    let high_mean = mean(&wf.high);

    let rms_var = wf
        .rms
        .iter()
        .map(|&x| (x - rms_mean).powi(2))
        .sum::<f32>()
        / n;
    let rms_std = rms_var.sqrt();

    let band_sum = (low_mean + mid_mean + high_mean).max(1e-6);
    let low_ratio = low_mean / band_sum;
    let mid_ratio = mid_mean / band_sum;
    let high_ratio = high_mean / band_sum;
    let crest = if rms_mean > 1e-6 {
        (peak_mean / rms_mean).min(10.0) / 10.0
    } else {
        0.0
    };
    let tempo_norm = (bpm / 180.0).clamp(0.0, 1.0);

    // Perceptual global energy proxy in 0..=1
    let energy_global = (rms_mean * 2.4 + low_mean * 0.8 + high_mean * 0.4).clamp(0.0, 1.0);

    let mut vec = vec![
        energy_global,
        rms_std.clamp(0.0, 1.0),
        low_ratio,
        mid_ratio,
        high_ratio,
        crest,
        tempo_norm,
        (peak_mean).clamp(0.0, 1.0),
    ];

    // L2-normalize so cosine similarity behaves cleanly
    let norm = vec.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for x in &mut vec {
            *x /= norm;
        }
    }

    (energy_global, vec)
}

/// Derives coarse DJ phrase segments (intro, build, drop, break, outro) from waveform energy + bars.
fn detect_segments(
    track_id: i64,
    duration_sec: f64,
    bars: &[f32],
    wf: &WaveformData,
) -> Vec<TrackSegment> {
    if duration_sec <= 1.0 || wf.rms.is_empty() {
        return Vec::new();
    }

    let n = wf.rms.len();
    let sample_energy = |start_s: f64, end_s: f64| -> f32 {
        let i0 = ((start_s / duration_sec) * n as f64).floor().clamp(0.0, (n - 1) as f64) as usize;
        let i1 = ((end_s / duration_sec) * n as f64).ceil().clamp((i0 + 1) as f64, n as f64) as usize;
        let slice = &wf.rms[i0..i1];
        if slice.is_empty() {
            0.0
        } else {
            (slice.iter().copied().sum::<f32>() / slice.len() as f32 * 2.4).clamp(0.0, 1.0)
        }
    };

    // Build 8-bar windows when a beat grid is present, otherwise split into 5 equal parts.
    let windows: Vec<(f64, f64, Option<i64>, Option<i64>)> = if bars.len() >= 16 {
        let step = 8usize;
        let mut w = Vec::new();
        let mut idx = 0;
        while idx < bars.len() {
            let next = (idx + step).min(bars.len() - 1);
            let start_s = bars[idx] as f64;
            let end_s = if next == bars.len() - 1 {
                duration_sec
            } else {
                bars[next] as f64
            };
            if end_s > start_s + 0.5 {
                w.push((start_s, end_s, Some(idx as i64), Some(next as i64)));
            }
            if next == bars.len() - 1 {
                break;
            }
            idx = next;
        }
        w
    } else {
        let parts = 5;
        let step = duration_sec / parts as f64;
        (0..parts)
            .map(|i| (i as f64 * step, (i + 1) as f64 * step, None, None))
            .collect()
    };

    if windows.is_empty() {
        return Vec::new();
    }

    let energies: Vec<f32> = windows
        .iter()
        .map(|&(s, e, _, _)| sample_energy(s, e))
        .collect();
    let avg_e = energies.iter().copied().sum::<f32>() / energies.len() as f32;
    let last_idx = windows.len() - 1;

    windows
        .into_iter()
        .enumerate()
        .map(|(i, (start_sec, end_sec, bar_start, bar_end))| {
            let e = energies[i];
            let label = if i == 0 {
                SegmentLabel::Intro
            } else if i == last_idx {
                SegmentLabel::Outro
            } else if e >= avg_e * 1.12 {
                SegmentLabel::Drop
            } else if i + 1 < energies.len() && energies[i + 1] > e + 0.08 {
                SegmentLabel::Build
            } else {
                SegmentLabel::Break
            };
            TrackSegment {
                track_id,
                label,
                start_sec,
                end_sec,
                bar_start,
                bar_end,
                energy_avg: e,
            }
        })
        .collect()
}

/// Decodes and analyzes a single audio file using `stratum-dsp`.
pub fn analyze_single_file(path: &Path) -> Result<AnalyzedTrackPayload> {
    let (file_size, mtime_epoch) = file_stat(path)?;
    let decoded = decode_file(path)?;
    let duration_sec = decoded.samples.len() as f64 / decoded.sample_rate.max(1) as f64;

    let config = AnalysisConfig::default();
    let res = analyze_audio(&decoded.samples, decoded.sample_rate, &config)?;
    let wf_raw = waveform_overview(&decoded.samples, decoded.sample_rate, WAVEFORM_POINTS)?;

    let waveform = WaveformData {
        peak: wf_raw.peak,
        rms: wf_raw.rms,
        low: wf_raw.low,
        mid: wf_raw.mid,
        high: wf_raw.high,
    };

    let (musical_key, camelot_key) = match res.key {
        Some(k) => {
            let (name, cam) = map_stratum_key(k);
            (Some(name), cam)
        }
        None => (None, None),
    };

    let mut seen_flags = HashSet::new();
    let flags: Vec<String> = res
        .confidence
        .flags
        .iter()
        .map(|f| format!("{f:?}"))
        .filter(|s| seen_flags.insert(s.clone()))
        .collect();

    let bpm_opt = if res.bpm > 0.0 { Some(res.bpm) } else { None };
    let (energy_global, vibe_vec) = compute_vibe_features(&waveform, res.bpm);

    let beat_grid = BeatGridData {
        beats: res.beat_grid.beats,
        downbeats: res.beat_grid.downbeats,
        bars: res.beat_grid.bars,
    };

    let segments = detect_segments(0, duration_sec, &beat_grid.bars, &waveform);
    let (artist, title) = parse_filename_artist_title(path);

    let meta = TrackMeta {
        id: 0,
        path: path.to_string_lossy().to_string(),
        file_size,
        mtime_epoch,
        content_hash: None,
        title,
        artist,
        album: None,
        genre: None,
        duration_sec: Some(duration_sec),
    };

    let analysis = TrackAnalysis {
        track_id: 0,
        analyzer_version: ANALYZER_VERSION.to_string(),
        bpm: bpm_opt,
        bpm_confidence: Some(res.confidence.bpm_confidence),
        musical_key,
        camelot_key,
        key_confidence: Some(res.confidence.key_confidence),
        grid_stability: Some(res.confidence.grid_stability),
        flags,
        beat_grid,
        waveform: Some(waveform),
        energy_global,
        vibe_vec,
    };

    Ok(AnalyzedTrackPayload {
        meta,
        analysis,
        segments,
    })
}

/// Recursively scans `dir`, skips unchanged tracks, analyzes dirty/new tracks in parallel,
/// and persists all results to SQLite.
pub fn index_directory(
    store: &mut Store,
    dir: &Path,
    workers: Option<usize>,
    force: bool,
) -> Result<IndexSummary> {
    let mut summary = IndexSummary::default();
    let mut to_analyze: Vec<PathBuf> = Vec::new();

    for entry in WalkDir::new(dir).follow_links(true).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if !is_supported_audio(path) {
            continue;
        }
        summary.scanned += 1;

        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let path_str = canonical.to_string_lossy().to_string();
        let (size, mtime) = match file_stat(&canonical) {
            Ok(v) => v,
            Err(e) => {
                summary.failed += 1;
                summary.errors.push((canonical, e.to_string()));
                continue;
            }
        };

        if !force
            && let Some((_id, false)) = store.check_track_status(&path_str, size, mtime)?
        {
            summary.skipped += 1;
            continue;
        }
        to_analyze.push(canonical);
    }

    if to_analyze.is_empty() {
        return Ok(summary);
    }

    let default_threads = std::thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1).max(1))
        .unwrap_or(2);
    let num_threads = workers.unwrap_or(default_threads).max(1);

    let pool = ThreadPoolBuilder::new()
        .num_threads(num_threads)
        .build()
        .map_err(|e| IndexerError::ThreadPool(e.to_string()))?;

    let results: Vec<(PathBuf, Result<AnalyzedTrackPayload>)> = pool.install(|| {
        to_analyze
            .par_iter()
            .map(|p| (p.clone(), analyze_single_file(p)))
            .collect()
    });

    for (path, res) in results {
        match res {
            Ok(mut payload) => {
                let track_id = store.upsert_track(&payload.meta)?;
                payload.analysis.track_id = track_id;
                for seg in &mut payload.segments {
                    seg.track_id = track_id;
                }
                store.save_analysis(&payload.analysis)?;
                store.save_segments(track_id, &payload.segments)?;
                summary.analyzed += 1;
            }
            Err(e) => {
                summary.failed += 1;
                summary.errors.push((path, e.to_string()));
            }
        }
    }

    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn write_test_wav(path: &Path, bpm: f32, freq_hz: f32, duration_sec: f32) {
        let sr = 44100u32;
        let total_samples = (sr as f32 * duration_sec) as usize;
        let beat_samples = (sr as f32 * 60.0 / bpm) as usize;

        let mut pcm = Vec::with_capacity(total_samples);
        for i in 0..total_samples {
            let t = i as f32 / sr as f32;
            let pos_in_beat = i % beat_samples;
            let kick_env = (-(pos_in_beat as f32) / (sr as f32 * 0.06)).exp();
            let kick = (2.0 * PI * 60.0 * t).sin() * kick_env * 0.7;
            // Simple triad pad
            let pad = ((2.0 * PI * freq_hz * t).sin()
                + 0.7 * (2.0 * PI * freq_hz * 1.1892 * t).sin()
                + 0.7 * (2.0 * PI * freq_hz * 1.4983 * t).sin())
                * 0.12;
            let sample = (kick + pad).clamp(-1.0, 1.0);
            pcm.push((sample * i16::MAX as f32) as i16);
        }

        let data_bytes = (pcm.len() * 2) as u32;
        let mut buf = Vec::with_capacity(44 + data_bytes as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&1u16.to_le_bytes()); // mono
        buf.extend_from_slice(&sr.to_le_bytes());
        buf.extend_from_slice(&(sr * 2).to_le_bytes());
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        for s in pcm {
            buf.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, buf).unwrap();
    }

    #[test]
    fn indexes_synthetic_wav_and_skips_unchanged() {
        let tmp = std::env::temp_dir().join(format!(
            "dj_copilot_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let wav = tmp.join("Test Artist - Groove 124.wav");
        write_test_wav(&wav, 124.0, 220.0, 12.0);

        let mut store = Store::open_in_memory().unwrap();
        let first = index_directory(&mut store, &tmp, Some(1), false).unwrap();
        assert_eq!(first.scanned, 1);
        assert_eq!(first.analyzed, 1);
        assert_eq!(first.failed, 0);

        let second = index_directory(&mut store, &tmp, Some(1), false).unwrap();
        assert_eq!(second.skipped, 1);
        assert_eq!(second.analyzed, 0);

        let cands = store.load_all_candidates().unwrap();
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].meta.artist.as_deref(), Some("Test Artist"));
        assert!(cands[0].analysis.bpm.is_some());
        assert!(!cands[0].analysis.vibe_vec.is_empty());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
