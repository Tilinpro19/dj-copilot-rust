use crate::camelot::{CamelotKey, HarmonicRelation};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackMeta {
    pub id: i64,
    pub path: String,
    pub file_size: i64,
    pub mtime_epoch: i64,
    pub content_hash: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub duration_sec: Option<f64>,
}

impl TrackMeta {
    pub fn display_name(&self) -> String {
        match (&self.artist, &self.title) {
            (Some(a), Some(t)) if !a.is_empty() && !t.is_empty() => format!("{a} - {t}"),
            (_, Some(t)) if !t.is_empty() => t.clone(),
            _ => std::path::Path::new(&self.path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&self.path)
                .to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BeatGridData {
    pub beats: Vec<f32>,
    pub downbeats: Vec<f32>,
    pub bars: Vec<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WaveformData {
    pub peak: Vec<f32>,
    pub rms: Vec<f32>,
    pub low: Vec<f32>,
    pub mid: Vec<f32>,
    pub high: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackAnalysis {
    pub track_id: i64,
    pub analyzer_version: String,
    pub bpm: Option<f32>,
    pub bpm_confidence: Option<f32>,
    pub musical_key: Option<String>,
    pub camelot_key: Option<CamelotKey>,
    pub key_confidence: Option<f32>,
    pub grid_stability: Option<f32>,
    pub flags: Vec<String>,
    pub beat_grid: BeatGridData,
    pub waveform: Option<WaveformData>,
    pub energy_global: f32,
    pub vibe_vec: Vec<f32>,
}

impl TrackAnalysis {
    pub fn has_flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f.eq_ignore_ascii_case(name))
    }

    pub fn has_weak_tonality(&self) -> bool {
        self.has_flag("WeakTonality")
            || self.key_confidence.map(|c| c < 0.25).unwrap_or(false)
    }

    pub fn has_tempo_variation(&self) -> bool {
        self.has_flag("TempoVariation")
            || self.has_flag("MultimodalBpm")
            || self.grid_stability.map(|g| g < 0.3).unwrap_or(false)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SegmentLabel {
    Intro,
    Build,
    Drop,
    Break,
    Outro,
}

impl SegmentLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Intro => "intro",
            Self::Build => "build",
            Self::Drop => "drop",
            Self::Break => "break",
            Self::Outro => "outro",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "intro" => Self::Intro,
            "build" => Self::Build,
            "drop" => Self::Drop,
            "break" => Self::Break,
            "outro" => Self::Outro,
            _ => Self::Break,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackSegment {
    pub track_id: i64,
    pub label: SegmentLabel,
    pub start_sec: f64,
    pub end_sec: f64,
    pub bar_start: Option<i64>,
    pub bar_end: Option<i64>,
    pub energy_avg: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EnergyMode {
    Build,
    #[default]
    Hold,
    Cooldown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeckState {
    pub deck_id: u8,
    pub track_id: i64,
    pub position_sec: f64,
    pub bpm_current: f32,
    pub key_camelot: Option<CamelotKey>,
    pub next_downbeat_sec: Option<f64>,
    pub bars_remaining_to_outro: Option<u32>,
    pub is_playing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateTrack {
    pub meta: TrackMeta,
    pub analysis: TrackAnalysis,
    pub segments: Vec<TrackSegment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    pub total: f32,
    pub harmonic: f32,
    pub harmonic_relation: Option<HarmonicRelation>,
    pub bpm: f32,
    pub bpm_delta_pct: f32,
    pub is_half_or_double_time: bool,
    pub energy_vibe: f32,
    pub energy_delta: f32,
    pub context: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransitionRecipe {
    pub kind: String,
    pub bars: u32,
    pub cue_in_sec: f64,
    pub cue_label: String,
    pub eq_swap: String,
    pub fx_hint: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recommendation {
    pub track_id: i64,
    pub display_name: String,
    pub path: String,
    pub bpm: Option<f32>,
    pub camelot_key: Option<CamelotKey>,
    pub energy_global: f32,
    pub score: ScoreBreakdown,
    pub recipe: TransitionRecipe,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownbeatCountdown {
    pub next_downbeat_sec: f64,
    pub seconds_until_downbeat: f64,
    pub beats_until_downbeat: f32,
    pub current_beat_in_bar: u8,
    pub bars_until_phrase: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FeedbackAction {
    Accepted,
    Dismissed,
    Skipped,
}

impl FeedbackAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Dismissed => "dismissed",
            Self::Skipped => "skipped",
        }
    }
}
