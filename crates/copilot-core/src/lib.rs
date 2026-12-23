pub mod camelot;
pub mod model;
pub mod recipe;
pub mod scoring;

pub use camelot::{CamelotKey, CamelotMode, HarmonicRelation, camelot_score};
pub use model::{
    BeatGridData, CandidateTrack, DeckState, DownbeatCountdown, EnergyMode, FeedbackAction,
    Recommendation, ScoreBreakdown, SegmentLabel, TrackAnalysis, TrackMeta, TrackSegment,
    TransitionRecipe, WaveformData,
};
pub use recipe::{compute_downbeat_countdown, generate_recipe};
pub use scoring::{
    RecommendationContext, ScoringWeights, bpm_score, recommend_top_k, vibe_cosine_similarity,
};
