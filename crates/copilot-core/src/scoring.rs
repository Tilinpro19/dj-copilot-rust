use crate::camelot::camelot_score;
use crate::model::{CandidateTrack, EnergyMode, Recommendation, ScoreBreakdown};
use crate::recipe::generate_recipe;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy)]
pub struct ScoringWeights {
    pub harmonic: f32,
    pub bpm: f32,
    pub energy_vibe: f32,
    pub context: f32,
}

impl Default for ScoringWeights {
    fn default() -> Self {
        Self {
            harmonic: 0.35,
            bpm: 0.30,
            energy_vibe: 0.20,
            context: 0.15,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RecommendationContext {
    pub energy_mode: EnergyMode,
    pub played_track_ids: HashSet<i64>,
    /// Positive or negative adjustment per candidate track_id from history/feedback (-50.0..=50.0).
    pub history_bias: HashMap<i64, f32>,
    /// Allow tracks outside ±8% BPM difference (open-format mode).
    pub open_format: bool,
    pub weights: ScoringWeights,
}

/// Computes BPM compatibility score (0..=100), percentage delta, and whether half/double time matched.
pub fn bpm_score(bpm_from: f32, bpm_to: f32) -> (f32, f32, bool) {
    if bpm_from <= 1.0 || bpm_to <= 1.0 {
        return (50.0, 0.0, false);
    }

    let ratios = [(1.0_f32, false), (0.5_f32, true), (2.0_f32, true)];
    let mut best_abs_pct = f32::MAX;
    let mut best_signed_pct = 0.0_f32;
    let mut best_scaled = false;

    for (scale, is_scaled) in ratios {
        let effective = bpm_to * scale;
        let signed_pct = ((effective - bpm_from) / bpm_from) * 100.0;
        let abs_pct = signed_pct.abs();
        if abs_pct < best_abs_pct {
            best_abs_pct = abs_pct;
            best_signed_pct = signed_pct;
            best_scaled = is_scaled;
        }
    }

    let mut score: f32 = if best_abs_pct <= 2.0 {
        100.0
    } else if best_abs_pct <= 4.0 {
        85.0
    } else if best_abs_pct <= 6.0 {
        65.0
    } else if best_abs_pct <= 8.0 {
        40.0
    } else {
        0.0
    };

    if best_scaled && score > 0.0 {
        // Small penalty for half/double-time vs native tempo match
        score = (score - 12.0).max(0.0);
    }

    (score, best_signed_pct, best_scaled)
}

/// Cosine similarity mapped to 0..=100. Returns 50.0 if either vector is empty or zero.
pub fn vibe_cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 50.0;
    }
    let mut dot = 0.0_f32;
    let mut norm_a = 0.0_f32;
    let mut norm_b = 0.0_f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
    }
    let denom = norm_a.sqrt() * norm_b.sqrt();
    if denom <= 1e-6 {
        return 50.0;
    }
    let cos = (dot / denom).clamp(-1.0, 1.0);
    ((cos + 1.0) * 50.0).clamp(0.0, 100.0)
}

fn energy_mode_fit(delta: f32, mode: EnergyMode) -> f32 {
    match mode {
        EnergyMode::Build => {
            // Ideal delta around +0.08..+0.20
            let dist = (delta - 0.12).abs();
            (100.0 - dist * 250.0).clamp(10.0, 100.0)
        }
        EnergyMode::Hold => {
            // Ideal delta near 0.0
            let dist = delta.abs();
            (100.0 - dist * 300.0).clamp(10.0, 100.0)
        }
        EnergyMode::Cooldown => {
            // Ideal delta around -0.08..-0.20
            let dist = (delta + 0.12).abs();
            (100.0 - dist * 250.0).clamp(10.0, 100.0)
        }
    }
}

pub fn score_candidate(
    from: &CandidateTrack,
    to: &CandidateTrack,
    ctx: &RecommendationContext,
) -> Option<ScoreBreakdown> {
    if from.meta.id == to.meta.id {
        return None;
    }

    let (bpm_s, bpm_delta_pct, is_half_or_double_time) = match (from.analysis.bpm, to.analysis.bpm)
    {
        (Some(a), Some(b)) => bpm_score(a, b),
        _ => (45.0, 0.0, false),
    };

    if !ctx.open_format && bpm_s <= 0.0 {
        return None;
    }

    let weak_tonality = from.analysis.has_weak_tonality() || to.analysis.has_weak_tonality();
    let (harmonic_s, harmonic_rel) = match (from.analysis.camelot_key, to.analysis.camelot_key) {
        (Some(a), Some(b)) => {
            let (s, r) = camelot_score(a, b, weak_tonality);
            (s, Some(r))
        }
        _ => (50.0, None),
    };

    let vibe_sim = vibe_cosine_similarity(&from.analysis.vibe_vec, &to.analysis.vibe_vec);
    let energy_delta = to.analysis.energy_global - from.analysis.energy_global;
    let mode_fit = energy_mode_fit(energy_delta, ctx.energy_mode);
    let energy_vibe_s = 0.60 * vibe_sim + 0.40 * mode_fit;

    let mut context_s = 50.0_f32;
    if let Some(&bias) = ctx.history_bias.get(&to.meta.id) {
        context_s += bias;
    }
    if ctx.played_track_ids.contains(&to.meta.id) {
        context_s -= 45.0;
    }
    let context_s = context_s.clamp(0.0, 100.0);

    let w = ctx.weights;
    let total = (w.harmonic * harmonic_s
        + w.bpm * bpm_s
        + w.energy_vibe * energy_vibe_s
        + w.context * context_s)
        .clamp(0.0, 100.0);

    Some(ScoreBreakdown {
        total,
        harmonic: harmonic_s,
        harmonic_relation: harmonic_rel,
        bpm: bpm_s,
        bpm_delta_pct,
        is_half_or_double_time,
        energy_vibe: energy_vibe_s,
        energy_delta,
        context: context_s,
    })
}

/// Returns the top `k` compatible tracks sorted by descending composite score.
pub fn recommend_top_k(
    from: &CandidateTrack,
    candidates: &[CandidateTrack],
    ctx: &RecommendationContext,
    k: usize,
) -> Vec<Recommendation> {
    if k == 0 {
        return Vec::new();
    }

    let mut scored: Vec<(usize, ScoreBreakdown)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(idx, cand)| Some((idx, score_candidate(from, cand, ctx)?)))
        .collect();

    let cmp = |a: &(usize, ScoreBreakdown), b: &(usize, ScoreBreakdown)| {
        b.1.total
            .partial_cmp(&a.1.total)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| candidates[a.0].meta.id.cmp(&candidates[b.0].meta.id))
    };

    if scored.len() > k {
        scored.select_nth_unstable_by(k, cmp);
        scored.truncate(k);
    }
    scored.sort_by(cmp);

    scored
        .into_iter()
        .map(|(idx, breakdown)| {
            let cand = &candidates[idx];
            let recipe = generate_recipe(from, cand, &breakdown);
            Recommendation {
                track_id: cand.meta.id,
                display_name: cand.meta.display_name(),
                path: cand.meta.path.clone(),
                bpm: cand.analysis.bpm,
                camelot_key: cand.analysis.camelot_key,
                energy_global: cand.analysis.energy_global,
                score: breakdown,
                recipe,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camelot::{CamelotKey, CamelotMode};
    use crate::model::{BeatGridData, TrackAnalysis, TrackMeta};

    fn dummy_track(id: i64, bpm: f32, key: (u8, CamelotMode), energy: f32) -> CandidateTrack {
        CandidateTrack {
            meta: TrackMeta {
                id,
                path: format!("/music/track_{id}.wav"),
                file_size: 1000,
                mtime_epoch: 0,
                content_hash: None,
                title: Some(format!("Track {id}")),
                artist: Some("Artist".into()),
                album: None,
                genre: None,
                duration_sec: Some(240.0),
            },
            analysis: TrackAnalysis {
                track_id: id,
                analyzer_version: "test".into(),
                bpm: Some(bpm),
                bpm_confidence: Some(0.95),
                musical_key: None,
                camelot_key: CamelotKey::new(key.0, key.1),
                key_confidence: Some(0.9),
                grid_stability: Some(0.9),
                flags: vec![],
                beat_grid: BeatGridData::default(),
                waveform: None,
                energy_global: energy,
                vibe_vec: vec![energy, 0.5, 0.3, 0.2],
            },
            segments: vec![],
        }
    }

    #[test]
    fn ranks_harmonic_and_bpm_match_first() {
        let from = dummy_track(1, 126.0, (8, CamelotMode::A), 0.6);
        let good = dummy_track(2, 127.0, (9, CamelotMode::A), 0.72);
        let clash = dummy_track(3, 132.0, (2, CamelotMode::A), 0.6);
        let too_far = dummy_track(4, 160.0, (8, CamelotMode::A), 0.6);

        let ctx = RecommendationContext {
            energy_mode: EnergyMode::Build,
            ..Default::default()
        };
        let recs = recommend_top_k(&from, &[clash, too_far, good], &ctx, 3);
        assert_eq!(recs.len(), 2); // track 4 filtered (>8% BPM)
        assert_eq!(recs[0].track_id, 2);
        assert!(recs[0].score.total > recs[1].score.total);
    }

    #[test]
    fn detects_double_time_match() {
        let (s, _, scaled) = bpm_score(140.0, 70.0);
        assert!(scaled);
        assert!(s > 80.0);
    }
}
