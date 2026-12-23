use crate::model::{
    BeatGridData, CandidateTrack, DownbeatCountdown, ScoreBreakdown, SegmentLabel, TransitionRecipe,
};

/// Generates a deterministic, DJ-friendly transition micro-recipe from two analyzed tracks.
pub fn generate_recipe(
    from: &CandidateTrack,
    to: &CandidateTrack,
    score: &ScoreBreakdown,
) -> TransitionRecipe {
    let outro_len_bars = from
        .segments
        .iter()
        .find(|s| s.label == SegmentLabel::Outro)
        .and_then(|s| match (s.bar_start, s.bar_end) {
            (Some(a), Some(b)) if b > a => Some((b - a) as u32),
            _ => None,
        })
        .unwrap_or(16);

    let intro_seg = to
        .segments
        .iter()
        .find(|s| s.label == SegmentLabel::Intro);
    let break_seg = to
        .segments
        .iter()
        .find(|s| s.label == SegmentLabel::Break);
    let drop_seg = to
        .segments
        .iter()
        .find(|s| s.label == SegmentLabel::Drop);

    let first_downbeat = to
        .analysis
        .beat_grid
        .downbeats
        .first()
        .copied()
        .unwrap_or(0.0) as f64;

    let bpm_delta_abs = score.bpm_delta_pct.abs();
    let energy_jump = score.energy_delta.abs();

    if to.analysis.has_tempo_variation() || from.analysis.has_tempo_variation() {
        return TransitionRecipe {
            kind: "safe_cut".into(),
            bars: 4,
            cue_in_sec: first_downbeat,
            cue_label: "Primer downbeat manual".into(),
            eq_swap: "Fade rápido sin encimar bombos".into(),
            fx_hint: "Echo out 1/2 beat en A + corte limpio".into(),
            reason: "Grid inestable detectado; prioriza mezcla corta y limpia".into(),
        };
    }

    if score.is_half_or_double_time {
        let cue_sec = break_seg
            .or(intro_seg)
            .map(|s| s.start_sec)
            .unwrap_or(first_downbeat);
        return TransitionRecipe {
            kind: "half_double_time".into(),
            bars: 4,
            cue_in_sec: cue_sec,
            cue_label: "Phrase downbeat limpio".into(),
            eq_swap: "Kill lows de A antes de soltar B".into(),
            fx_hint: "Loop de 4 beats en A + echo out".into(),
            reason: "Relación half/double-time; entra en frase limpia de 4 compases".into(),
        };
    }

    if bpm_delta_abs <= 3.0 && energy_jump > 0.20 {
        let cue_sec = drop_seg
            .map(|s| (s.start_sec - 7.5).max(first_downbeat))
            .or_else(|| intro_seg.map(|s| s.start_sec))
            .unwrap_or(first_downbeat);
        return TransitionRecipe {
            kind: "energy_drop_swap".into(),
            bars: 8,
            cue_in_sec: cue_sec,
            cue_label: "4 compases antes del drop/vocal".into(),
            eq_swap: "Cut rápido de Low A justo en el downbeat del drop".into(),
            fx_hint: "Reverb/Echo tail en A en el compás 8".into(),
            reason: "BPM cercano con salto de energía; impacto limpio en 8 compases".into(),
        };
    }

    if bpm_delta_abs <= 3.0 && outro_len_bars >= 12 {
        let cue_sec = intro_seg.map(|s| s.start_sec).unwrap_or(first_downbeat);
        return TransitionRecipe {
            kind: "long_blend".into(),
            bars: 16,
            cue_in_sec: cue_sec,
            cue_label: "Inicio de intro percusiva".into(),
            eq_swap: "Low B al 0%, subir a 100% en bar 9 (bajar Low A)".into(),
            fx_hint: "HPF suave en A desde bar 13".into(),
            reason: "BPM muy cercano y outro amplio; mezcla larga y progresiva".into(),
        };
    }

    let cue_sec = break_seg
        .or(intro_seg)
        .map(|s| s.start_sec)
        .unwrap_or(first_downbeat);
    TransitionRecipe {
        kind: "medium_blend".into(),
        bars: 8,
        cue_in_sec: cue_sec,
        cue_label: "Break o intro sin vocal".into(),
        eq_swap: "Mantener mids limpios; swap de Low en bar 5".into(),
        fx_hint: "Sync activo + HPF progresivo en A".into(),
        reason: "Diferencia media de BPM; 8 compases controlados con HPF".into(),
    }
}

/// Computes the live countdown to the next downbeat and next 8-bar phrase boundary.
pub fn compute_downbeat_countdown(
    grid: &BeatGridData,
    position_sec: f64,
    bpm_fallback: f32,
) -> Option<DownbeatCountdown> {
    let beat_duration = if bpm_fallback > 1.0 {
        60.0 / bpm_fallback as f64
    } else {
        return None;
    };

    if grid.downbeats.is_empty() {
        // Fallback synthetic 4/4 grid anchored at 0.0
        let bar_dur = beat_duration * 4.0;
        let current_bar = (position_sec / bar_dur).floor().max(0.0) as u32;
        let next_downbeat_sec = (current_bar + 1) as f64 * bar_dur;
        let seconds_until = (next_downbeat_sec - position_sec).max(0.0);
        let beats_until = (seconds_until / beat_duration) as f32;
        let beat_in_bar = ((position_sec % bar_dur) / beat_duration).floor() as u8 + 1;
        let bars_until_phrase = 8 - (current_bar % 8);
        return Some(DownbeatCountdown {
            next_downbeat_sec,
            seconds_until_downbeat: seconds_until,
            beats_until_downbeat: beats_until,
            current_beat_in_bar: beat_in_bar.clamp(1, 4),
            bars_until_phrase,
        });
    }

    let idx = grid
        .downbeats
        .partition_point(|&t| (t as f64) <= position_sec);

    let (next_downbeat_sec, prev_downbeat_sec, bar_index) = if idx < grid.downbeats.len() {
        let next = grid.downbeats[idx] as f64;
        let prev = if idx > 0 {
            grid.downbeats[idx - 1] as f64
        } else {
            (next - beat_duration * 4.0).max(0.0)
        };
        (next, prev, idx as u32)
    } else {
        let last = *grid.downbeats.last()? as f64;
        let bar_dur = beat_duration * 4.0;
        let extra_bars = ((position_sec - last) / bar_dur).floor().max(0.0) as u32 + 1;
        let next = last + extra_bars as f64 * bar_dur;
        let prev = next - bar_dur;
        (next, prev, grid.downbeats.len() as u32 + extra_bars - 1)
    };

    let bar_len = (next_downbeat_sec - prev_downbeat_sec).max(beat_duration);
    let est_beat_len = bar_len / 4.0;
    let seconds_until = (next_downbeat_sec - position_sec).max(0.0);
    let beats_until = (seconds_until / est_beat_len) as f32;
    let elapsed_in_bar = (position_sec - prev_downbeat_sec).max(0.0);
    let beat_in_bar = ((elapsed_in_bar / est_beat_len).floor() as u8 + 1).clamp(1, 4);
    let bars_until_phrase = 8 - (bar_index % 8);

    Some(DownbeatCountdown {
        next_downbeat_sec,
        seconds_until_downbeat: seconds_until,
        beats_until_downbeat: beats_until,
        current_beat_in_bar: beat_in_bar,
        bars_until_phrase,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_countdown_on_real_grid() {
        let grid = BeatGridData {
            beats: vec![],
            downbeats: vec![0.0, 2.0, 4.0, 6.0, 8.0],
            bars: vec![0.0, 2.0, 4.0, 6.0, 8.0],
        };
        let cd = compute_downbeat_countdown(&grid, 2.5, 120.0).unwrap();
        assert!((cd.next_downbeat_sec - 4.0).abs() < 1e-6);
        assert!((cd.seconds_until_downbeat - 1.5).abs() < 1e-6);
        assert_eq!(cd.current_beat_in_bar, 2);
    }
}
