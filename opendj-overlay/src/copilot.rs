//! DJ Copilot side-panel controller (Phase 4 integration).
//!
//! Runs strictly on the Slint UI thread (~20 Hz throttled) and never touches
//! the real-time audio callback.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use copilot_bridge::{CopilotEngine, CopilotSnapshot, FeedbackRequest};
use copilot_core::{CamelotKey, DeckState, EnergyMode, FeedbackAction, Recommendation};
use copilot_store::Store;
use opendj_engine::{Source, Track, NUM_DECKS};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::browser::Browser;
use crate::deck_display::Decks;
use crate::{AppWindow, CopilotTrackItem, CopilotUi};

const TICK_INTERVAL: Duration = Duration::from_millis(50);

pub(crate) struct CopilotController {
    engine: Option<CopilotEngine>,
    db_path: PathBuf,
    last_master_track_id: Option<i64>,
    last_rec_ids: Vec<i64>,
    last_tick: Instant,
}

impl CopilotController {
    pub(crate) fn install(app: &AppWindow, browser: Rc<RefCell<Browser>>) -> Rc<RefCell<Self>> {
        let db_path = resolve_db_path();
        let (engine, initial_status) = open_engine(&db_path);

        let controller = Rc::new(RefCell::new(Self {
            engine,
            db_path,
            last_master_track_id: None,
            last_rec_ids: Vec::new(),
            last_tick: Instant::now() - TICK_INTERVAL,
        }));

        let ui = app.global::<CopilotUi>();
        ui.set_status(initial_status.into());
        ui.set_energy_mode("hold".into());

        // mode-changed(mode)
        {
            let ctrl = controller.clone();
            let weak = app.as_weak();
            ui.on_mode_changed(move |mode| {
                let parsed = parse_energy_mode(&mode);
                let mut c = ctrl.borrow_mut();
                if let Some(engine) = &mut c.engine {
                    engine.set_energy_mode(parsed);
                    let snap = if let Some(deck) = engine.current_snapshot().master_deck {
                        engine.update_deck_state(deck).ok()
                    } else {
                        Some(engine.current_snapshot())
                    };
                    if let (Some(app), Some(snap)) = (weak.upgrade(), snap) {
                        c.apply_snapshot(&app, &snap);
                    }
                } else if let Some(app) = weak.upgrade() {
                    app.global::<CopilotUi>().set_energy_mode(energy_mode_str(parsed).into());
                }
            });
        }

        // load-track(track_id, path)
        {
            let ctrl = controller.clone();
            let browser = browser.clone();
            let weak = app.as_weak();
            ui.on_load_track(move |track_id, path| {
                let loaded = browser.borrow_mut().load_file_to_free_deck(Path::new(path.as_str()));
                let mut c = ctrl.borrow_mut();
                if let (Some(from_id), Some(engine)) = (c.last_master_track_id, &mut c.engine) {
                    let _ = engine.record_feedback(FeedbackRequest {
                        from_track_id: from_id,
                        suggested_id: i64::from(track_id),
                        action: FeedbackAction::Accepted,
                        score_at_time: None,
                    });
                }
                if let Some(app) = weak.upgrade() {
                    let msg = if loaded {
                        "Loaded on free deck"
                    } else {
                        "No free deck or missing file"
                    };
                    app.global::<CopilotUi>().set_status(msg.into());
                }
            });
        }

        // dismiss-track(track_id)
        {
            let ctrl = controller.clone();
            let weak = app.as_weak();
            ui.on_dismiss_track(move |track_id| {
                let mut c = ctrl.borrow_mut();
                let snap = if let (Some(from_id), Some(engine)) =
                    (c.last_master_track_id, &mut c.engine)
                {
                    let _ = engine.record_feedback(FeedbackRequest {
                        from_track_id: from_id,
                        suggested_id: i64::from(track_id),
                        action: FeedbackAction::Dismissed,
                        score_at_time: None,
                    });
                    engine
                        .current_snapshot()
                        .master_deck
                        .and_then(|d| engine.update_deck_state(d).ok())
                } else {
                    None
                };
                if let (Some(app), Some(snap)) = (weak.upgrade(), snap) {
                    c.apply_snapshot(&app, &snap);
                }
            });
        }

        // reload-db()
        {
            let ctrl = controller.clone();
            let weak = app.as_weak();
            ui.on_reload_db(move || {
                let mut c = ctrl.borrow_mut();
                let status = if let Some(engine) = &mut c.engine {
                    match engine.reload_library() {
                        Ok(n) => format!("Reloaded · {n} tracks"),
                        Err(e) => format!("Reload error: {e}"),
                    }
                } else {
                    let (engine, msg) = open_engine(&c.db_path);
                    c.engine = engine;
                    msg
                };
                c.last_rec_ids.clear();
                if let Some(app) = weak.upgrade() {
                    app.global::<CopilotUi>().set_status(status.into());
                }
            });
        }

        controller
    }

    /// Polled from the UI frame loop; throttled to ~20 Hz.
    pub(crate) fn tick(&mut self, app: &AppWindow, decks: &Decks, tracks: &[Option<Arc<Track>>]) {
        if self.last_tick.elapsed() < TICK_INTERVAL {
            return;
        }
        self.last_tick = Instant::now();

        let Some(engine) = &mut self.engine else {
            return;
        };

        let preferred = app.get_player_deck().clamp(0, NUM_DECKS as i32 - 1) as usize;
        let Some((deck_idx, track, pos_sec, bpm, is_playing)) = decks.master_state(tracks, preferred)
        else {
            return;
        };

        let Source::File(path) = &track.source else {
            return;
        };
        let track_id = resolve_track_id(engine, path);
        let Some(track_id) = track_id else {
            if self.last_master_track_id.is_some() {
                self.last_master_track_id = None;
                self.last_rec_ids.clear();
                let ui = app.global::<CopilotUi>();
                ui.set_master_title(display_track_name(track).into());
                ui.set_master_bpm(format!("{bpm:.1}").into());
                ui.set_master_camelot(
                    if track.key.is_empty() { "--" } else { &track.key }.into(),
                );
                ui.set_recommendations(ModelRc::new(VecModel::default()));
                ui.set_status("Master track not indexed in copilot.db".into());
            }
            return;
        };

        self.last_master_track_id = Some(track_id);
        let deck_state = DeckState {
            deck_id: (deck_idx + 1) as u8,
            track_id,
            position_sec: pos_sec,
            bpm_current: bpm,
            key_camelot: CamelotKey::from_musical_key(&track.key),
            next_downbeat_sec: None,
            bars_remaining_to_outro: None,
            is_playing,
        };

        if let Ok(snap) = engine.update_deck_state(deck_state) {
            self.apply_snapshot(app, &snap);
        }
    }

    fn apply_snapshot(&mut self, app: &AppWindow, snap: &CopilotSnapshot) {
        let ui = app.global::<CopilotUi>();
        ui.set_energy_mode(energy_mode_str(snap.energy_mode).into());
        if let Some(name) = &snap.master_name {
            ui.set_master_title(name.as_str().into());
        }
        if let Some(deck) = &snap.master_deck {
            ui.set_master_bpm(format!("{:.1}", deck.bpm_current).into());
            ui.set_master_camelot(
                deck.key_camelot
                    .map(|k| k.to_string())
                    .unwrap_or_else(|| "--".into())
                    .into(),
            );
        }
        if let Some(cd) = &snap.countdown {
            ui.set_current_beat(i32::from(cd.current_beat_in_bar));
            ui.set_bars_until_phrase(cd.bars_until_phrase as i32);
            // Convert beats remaining until next downbeat (0..4) into 0.0..=1.0 progress.
            let progress = (1.0 - (cd.beats_until_downbeat / 4.0)).clamp(0.0, 1.0);
            ui.set_downbeat_progress(progress);
        }

        let new_ids: Vec<i64> = snap.recommendations.iter().map(|r| r.track_id).collect();
        if new_ids != self.last_rec_ids {
            self.last_rec_ids = new_ids;
            let items: Vec<CopilotTrackItem> = snap
                .recommendations
                .iter()
                .map(recommendation_to_item)
                .collect();
            ui.set_recommendations(ModelRc::new(VecModel::from(items)));
            ui.set_selected_index(0);
        }
        ui.set_status(
            format!(
                "{} tracks · {:.2} ms",
                snap.library_size, snap.compute_time_ms
            )
            .into(),
        );
    }
}

fn resolve_db_path() -> PathBuf {
    if let Ok(env_path) = std::env::var("COPILOT_DB") {
        if !env_path.trim().is_empty() {
            return PathBuf::from(env_path);
        }
    }
    if let Some(cfg) = crate::settings::config_dir() {
        let p = cfg.join("copilot.db");
        if p.exists() {
            return p;
        }
    }
    let sibling = PathBuf::from("../dj-copilot-rust/copilot.db");
    if sibling.exists() {
        return sibling;
    }
    crate::settings::config_dir()
        .map(|d| d.join("copilot.db"))
        .unwrap_or_else(|| PathBuf::from("copilot.db"))
}

fn open_engine(path: &Path) -> (Option<CopilotEngine>, String) {
    if !path.exists() {
        return (
            None,
            format!("No copilot.db ({}); set COPILOT_DB or index first", path.display()),
        );
    }
    match Store::open(path).and_then(|s| Ok(CopilotEngine::new(s))) {
        Ok(Ok(engine)) => {
            let n = engine.library_size();
            (Some(engine), format!("Ready · {n} tracks"))
        }
        Ok(Err(e)) => (None, format!("Copilot engine error: {e}")),
        Err(e) => (None, format!("Copilot DB error: {e}")),
    }
}

fn resolve_track_id(engine: &CopilotEngine, path: &Path) -> Option<i64> {
    if let Some(s) = path.to_str() {
        if let Some(id) = engine.track_id_by_path(s) {
            return Some(id);
        }
    }
    std::fs::canonicalize(path)
        .ok()
        .and_then(|p| p.to_str().and_then(|s| engine.track_id_by_path(s)))
}

fn display_track_name(track: &Track) -> String {
    if !track.artist.is_empty() && !track.title.is_empty() {
        format!("{} - {}", track.artist, track.title)
    } else if !track.title.is_empty() {
        track.title.clone()
    } else {
        "Unknown track".into()
    }
}

fn parse_energy_mode(mode: &str) -> EnergyMode {
    match mode.to_ascii_lowercase().as_str() {
        "build" => EnergyMode::Build,
        "cooldown" => EnergyMode::Cooldown,
        _ => EnergyMode::Hold,
    }
}

fn energy_mode_str(mode: EnergyMode) -> &'static str {
    match mode {
        EnergyMode::Build => "build",
        EnergyMode::Hold => "hold",
        EnergyMode::Cooldown => "cooldown",
    }
}

fn recommendation_to_item(r: &Recommendation) -> CopilotTrackItem {
    let energy_arrow = if r.score.energy_delta > 0.08 {
        "↑"
    } else if r.score.energy_delta < -0.08 {
        "↓"
    } else {
        "→"
    };
    CopilotTrackItem {
        track_id: r.track_id as i32,
        display_name: r.display_name.clone().into(),
        path: r.path.clone().into(),
        bpm_label: r
            .bpm
            .map(|b| format!("{b:.1}"))
            .unwrap_or_else(|| "--.-".into())
            .into(),
        bpm_delta_label: format!("{:+.1}%", r.score.bpm_delta_pct).into(),
        camelot_label: r
            .camelot_key
            .map(|k| k.to_string())
            .unwrap_or_else(|| "--".into())
            .into(),
        energy_arrow: energy_arrow.into(),
        score_label: format!("{}%", (r.score.total * 100.0).round() as i32).into(),
        recipe_bars: r.recipe.bars as i32,
        recipe_cue_label: r.recipe.cue_label.clone().into(),
        recipe_eq_swap: r.recipe.eq_swap.clone().into(),
        recipe_fx_hint: r.recipe.fx_hint.clone().into(),
        recipe_reason: r.recipe.reason.clone().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_energy_modes_cleanly() {
        assert_eq!(parse_energy_mode("build"), EnergyMode::Build);
        assert_eq!(parse_energy_mode("hold"), EnergyMode::Hold);
        assert_eq!(parse_energy_mode("cooldown"), EnergyMode::Cooldown);
        assert_eq!(parse_energy_mode("other"), EnergyMode::Hold);
    }
}
