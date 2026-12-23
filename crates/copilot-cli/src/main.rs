use clap::{Parser, Subcommand, ValueEnum};
use copilot_bridge::{CopilotEngine, HttpServerConfig, serve_http};
use copilot_core::{
    DeckState, EnergyMode, FeedbackAction, RecommendationContext, compute_downbeat_countdown,
    recommend_top_k,
};
use copilot_indexer::index_directory;
use copilot_store::Store;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(
    name = "copilot-cli",
    about = "Local, deterministic DJ Copilot engine (stratum-dsp + SQLite)"
)]
struct Cli {
    /// Path to SQLite database file
    #[arg(long, global = true, default_value = "dj_copilot.db")]
    db: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Copy, Clone, ValueEnum)]
enum CliEnergyMode {
    Build,
    Hold,
    Cooldown,
}

impl From<CliEnergyMode> for EnergyMode {
    fn from(m: CliEnergyMode) -> Self {
        match m {
            CliEnergyMode::Build => EnergyMode::Build,
            CliEnergyMode::Hold => EnergyMode::Hold,
            CliEnergyMode::Cooldown => EnergyMode::Cooldown,
        }
    }
}

#[derive(Copy, Clone, ValueEnum)]
enum CliFeedbackAction {
    Accepted,
    Dismissed,
    Skipped,
}

impl From<CliFeedbackAction> for FeedbackAction {
    fn from(a: CliFeedbackAction) -> Self {
        match a {
            CliFeedbackAction::Accepted => FeedbackAction::Accepted,
            CliFeedbackAction::Dismissed => FeedbackAction::Dismissed,
            CliFeedbackAction::Skipped => FeedbackAction::Skipped,
        }
    }
}

#[derive(Subcommand)]
enum Commands {
    /// Scan and analyze a music folder into SQLite
    Index {
        /// Directory containing audio files
        dir: PathBuf,
        /// Number of parallel worker threads
        #[arg(long)]
        workers: Option<usize>,
        /// Re-analyze all tracks even if unchanged
        #[arg(long)]
        force: bool,
    },
    /// List indexed tracks
    List,
    /// Recommend top compatible next tracks with transition micro-recipes
    Recommend {
        /// Current master deck track ID
        #[arg(long)]
        track: i64,
        /// Target energy direction
        #[arg(long, value_enum, default_value_t = CliEnergyMode::Hold)]
        mode: CliEnergyMode,
        /// Number of recommendations to return
        #[arg(long, default_value_t = 3)]
        top: usize,
        /// Allow tracks beyond ±8% BPM difference
        #[arg(long)]
        open_format: bool,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Compute live downbeat countdown at a given track position
    Countdown {
        #[arg(long)]
        track: i64,
        #[arg(long)]
        pos: f64,
    },
    /// Log user feedback for a suggestion to adapt future rankings
    Feedback {
        #[arg(long)]
        from: i64,
        #[arg(long)]
        suggested: i64,
        #[arg(long, value_enum)]
        action: CliFeedbackAction,
    },
    /// Run the local HTTP/JSON bridge server for openDJ or external UIs
    Serve {
        /// Address to bind (default: 127.0.0.1:7878)
        #[arg(long, default_value = "127.0.0.1:7878")]
        bind: String,
    },
    /// Simulate live deck playback ticking toward downbeats in the terminal
    Simulate {
        /// Master track ID to simulate
        #[arg(long)]
        track: i64,
        /// Energy mode
        #[arg(long, value_enum, default_value_t = CliEnergyMode::Hold)]
        mode: CliEnergyMode,
        /// Start position in seconds
        #[arg(long, default_value_t = 0.0)]
        start_sec: f64,
        /// Number of ticks to simulate
        #[arg(long, default_value_t = 16)]
        ticks: usize,
        /// Milliseconds between ticks (set 0 for instant dry-run)
        #[arg(long, default_value_t = 250)]
        interval_ms: u64,
    },
    /// Show library statistics
    Stats,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let mut store = Store::open(&cli.db)?;

    match cli.command {
        Commands::Index {
            dir,
            workers,
            force,
        } => {
            let start = Instant::now();
            let summary = index_directory(&mut store, &dir, workers, force)?;
            let elapsed = start.elapsed();
            println!(
                "Indexed {:?} in {:.2}s | scanned: {}, analyzed: {}, skipped: {}, failed: {}",
                dir,
                elapsed.as_secs_f64(),
                summary.scanned,
                summary.analyzed,
                summary.skipped,
                summary.failed
            );
            for (path, err) in &summary.errors {
                eprintln!("  error: {} -> {}", path.display(), err);
            }
        }
        Commands::List => {
            let tracks = store.load_all_candidates()?;
            if tracks.is_empty() {
                println!(
                    "No analyzed tracks in {:?}. Run `copilot-cli index <dir>` first.",
                    cli.db
                );
                return Ok(());
            }
            println!("{:<4} {:<7} {:<5} {:<6} TRACK", "ID", "BPM", "KEY", "ENG");
            println!("{}", "-".repeat(64));
            for t in tracks {
                let bpm = t
                    .analysis
                    .bpm
                    .map(|b| format!("{b:6.1}"))
                    .unwrap_or_else(|| "   -  ".into());
                let key = t
                    .analysis
                    .camelot_key
                    .map(|k| k.to_string())
                    .unwrap_or_else(|| "-".into());
                println!(
                    "{:<4} {:<7} {:<5} {:<6.2} {}",
                    t.meta.id,
                    bpm,
                    key,
                    t.analysis.energy_global,
                    t.meta.display_name()
                );
            }
        }
        Commands::Recommend {
            track,
            mode,
            top,
            open_format,
            json,
        } => {
            let Some(from) = store.load_candidate(track)? else {
                eprintln!("Track ID {track} not found in {:?}", cli.db);
                std::process::exit(1);
            };
            let candidates = store.load_all_candidates()?;
            let history_bias = store.history_bias_for(track)?;

            let ctx = RecommendationContext {
                energy_mode: mode.into(),
                history_bias,
                open_format,
                ..Default::default()
            };

            let t0 = Instant::now();
            let recs = recommend_top_k(&from, &candidates, &ctx, top);
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

            if json {
                println!("{}", serde_json::to_string_pretty(&recs)?);
                return Ok(());
            }

            println!(
                "Master: [{}] {} | BPM: {} | Key: {} | Energy: {:.2} (scored {} tracks in {:.2} ms)\n",
                from.meta.id,
                from.meta.display_name(),
                from.analysis
                    .bpm
                    .map(|b| format!("{b:.1}"))
                    .unwrap_or_else(|| "-".into()),
                from.analysis
                    .camelot_key
                    .map(|k| k.to_string())
                    .unwrap_or_else(|| "-".into()),
                from.analysis.energy_global,
                candidates.len().saturating_sub(1),
                elapsed_ms,
            );

            if recs.is_empty() {
                println!("No compatible candidates found (try --open-format).");
                return Ok(());
            }

            for (idx, r) in recs.iter().enumerate() {
                let key_s = r
                    .camelot_key
                    .map(|k| k.to_string())
                    .unwrap_or_else(|| "-".into());
                let bpm_s = r
                    .bpm
                    .map(|b| format!("{b:.1}"))
                    .unwrap_or_else(|| "-".into());
                let energy_arrow = if r.score.energy_delta > 0.05 {
                    "↑"
                } else if r.score.energy_delta < -0.05 {
                    "↓"
                } else {
                    "="
                };
                println!(
                    "#{rank} [{id}] {name} — Score {total:.1}/100",
                    rank = idx + 1,
                    id = r.track_id,
                    name = r.display_name,
                    total = r.score.total
                );
                println!(
                    "   BPM: {bpm_s} ({delta:+.1}%) | Key: {key_s} | Energy: {eng:.2} ({energy_arrow})",
                    delta = r.score.bpm_delta_pct,
                    eng = r.energy_global,
                );
                println!(
                    "   Receta ({bars} bars, {kind}): Cue {cue:.1}s ({cue_lbl})",
                    bars = r.recipe.bars,
                    kind = r.recipe.kind,
                    cue = r.recipe.cue_in_sec,
                    cue_lbl = r.recipe.cue_label
                );
                println!("   EQ: {} | FX: {}", r.recipe.eq_swap, r.recipe.fx_hint);
                println!("   Nota: {}\n", r.recipe.reason);
            }
        }
        Commands::Countdown { track, pos } => {
            let Some(cand) = store.load_candidate(track)? else {
                eprintln!("Track ID {track} not found.");
                std::process::exit(1);
            };
            let bpm = cand.analysis.bpm.unwrap_or(120.0);
            if let Some(cd) = compute_downbeat_countdown(&cand.analysis.beat_grid, pos, bpm) {
                println!("{}", serde_json::to_string_pretty(&cd)?);
            } else {
                eprintln!("Unable to compute countdown (invalid BPM).");
                std::process::exit(1);
            }
        }
        Commands::Feedback {
            from,
            suggested,
            action,
        } => {
            store.record_feedback(None, from, suggested, action.into(), None)?;
            println!("Recorded feedback for {from} -> {suggested}.");
        }
        Commands::Serve { bind } => {
            let engine = CopilotEngine::new(store)?;
            serve_http(engine, HttpServerConfig { bind_addr: bind })?;
        }
        Commands::Simulate {
            track,
            mode,
            start_sec,
            ticks,
            interval_ms,
        } => {
            let Some(cand) = store.load_candidate(track)? else {
                eprintln!("Track ID {track} not found.");
                std::process::exit(1);
            };
            let bpm = cand.analysis.bpm.unwrap_or(124.0);
            let key = cand.analysis.camelot_key;
            let mut engine = CopilotEngine::new(store)?;
            engine.set_energy_mode(mode.into());

            let step_sec = if interval_ms == 0 {
                0.25
            } else {
                interval_ms as f64 / 1000.0
            };

            for i in 0..ticks {
                let pos = start_sec + i as f64 * step_sec;
                let snap = engine.update_deck_state(DeckState {
                    deck_id: 1,
                    track_id: track,
                    position_sec: pos,
                    bpm_current: bpm,
                    key_camelot: key,
                    next_downbeat_sec: None,
                    bars_remaining_to_outro: Some(16),
                    is_playing: true,
                })?;

                if i == 0 {
                    println!(
                        "Simulating [{}] {} ({:.1} BPM, {}) | Top {} ready ({:.2} ms)",
                        track,
                        snap.master_name.as_deref().unwrap_or("-"),
                        bpm,
                        key.map(|k| k.to_string()).unwrap_or_else(|| "-".into()),
                        snap.recommendations.len(),
                        snap.compute_time_ms
                    );
                    if let Some(top1) = snap.recommendations.first() {
                        println!(
                            "  Next #1: {} ({:.1}/100) -> {} bars | {}",
                            top1.display_name,
                            top1.score.total,
                            top1.recipe.bars,
                            top1.recipe.eq_swap
                        );
                    }
                    println!();
                }

                if let Some(cd) = &snap.countdown {
                    let bar_dots: String = (1..=4u8)
                        .map(|b| {
                            if b == cd.current_beat_in_bar {
                                "●"
                            } else {
                                "○"
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    println!(
                        "t={pos:6.2}s | [{bar_dots}] beat {}/4 | downbeat in {:.2}s ({:.1} beats) | phrase in {} bars",
                        cd.current_beat_in_bar,
                        cd.seconds_until_downbeat,
                        cd.beats_until_downbeat,
                        cd.bars_until_phrase
                    );
                }

                if interval_ms > 0 && i + 1 < ticks {
                    std::thread::sleep(Duration::from_millis(interval_ms));
                }
            }
        }
        Commands::Stats => {
            let s = store.stats()?;
            println!("Database: {:?}", cli.db);
            println!("  Total tracks:       {}", s.total_tracks);
            println!("  Analyzed tracks:    {}", s.analyzed_tracks);
            println!(
                "  Average BPM:        {}",
                s.avg_bpm
                    .map(|b| format!("{b:.1}"))
                    .unwrap_or_else(|| "-".into())
            );
            println!("  Transitions logged: {}", s.transitions_logged);
        }
    }

    Ok(())
}
