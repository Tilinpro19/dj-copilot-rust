use copilot_core::{
    BeatGridData, CamelotKey, CamelotMode, CandidateTrack, EnergyMode, RecommendationContext,
    TrackAnalysis, TrackMeta, recommend_top_k,
};
use std::time::Instant;

fn generate_synthetic_library(count: usize) -> Vec<CandidateTrack> {
    let mut lib = Vec::with_capacity(count);
    for i in 0..count {
        let id = (i + 1) as i64;
        // Deterministic pseudo-random spread across 115..140 BPM, 1A..12B, energy 0.2..0.95
        let h = ((i as u64)
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407))
            >> 32;
        let bpm = 115.0 + (h % 260) as f32 * 0.1;
        let num = ((h >> 8) % 12) as u8 + 1;
        let mode = if (h >> 12) & 1 == 0 {
            CamelotMode::A
        } else {
            CamelotMode::B
        };
        let energy = 0.2 + ((h >> 13) % 75) as f32 * 0.01;
        let v1 = ((h >> 20) % 100) as f32 * 0.01;
        let v2 = ((h >> 24) % 100) as f32 * 0.01;
        let v3 = 1.0 - (v1 * 0.5 + v2 * 0.5).min(0.95);

        lib.push(CandidateTrack {
            meta: TrackMeta {
                id,
                path: format!("/library/track_{id:05}.flac"),
                file_size: 40_000_000,
                mtime_epoch: 1_700_000_000,
                content_hash: None,
                title: Some(format!("Track {id}")),
                artist: Some(format!("Artist {}", id % 500)),
                album: None,
                genre: None,
                duration_sec: Some(300.0),
            },
            analysis: TrackAnalysis {
                track_id: id,
                analyzer_version: "bench".into(),
                bpm: Some(bpm),
                bpm_confidence: Some(0.95),
                musical_key: None,
                camelot_key: CamelotKey::new(num, mode),
                key_confidence: Some(0.9),
                grid_stability: Some(0.92),
                flags: vec![],
                beat_grid: BeatGridData::default(),
                waveform: None,
                energy_global: energy,
                vibe_vec: vec![energy, 0.15, v1, v2, v3, 0.3, bpm / 180.0, 0.8],
            },
            segments: vec![],
        });
    }
    lib
}

fn main() {
    let n = 10_000usize;
    let iterations = 100usize;
    let library = generate_synthetic_library(n);
    let ctx = RecommendationContext {
        energy_mode: EnergyMode::Build,
        ..Default::default()
    };

    // Warmup
    let _ = recommend_top_k(&library[0], &library, &ctx, 3);

    let mut timings_ms = Vec::with_capacity(iterations);
    for i in 0..iterations {
        let master = &library[(i * 97) % n];
        let t0 = Instant::now();
        let recs = recommend_top_k(master, &library, &ctx, 3);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(recs.len(), 3);
        timings_ms.push(elapsed_ms);
    }

    timings_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p50 = timings_ms[iterations / 2];
    let p95 = timings_ms[(iterations * 95) / 100];
    let p99 = timings_ms[(iterations * 99) / 100];
    let avg = timings_ms.iter().sum::<f64>() / iterations as f64;

    println!("Benchmark: recommend_top_k over {n} tracks ({iterations} runs)");
    println!("  avg: {avg:.3} ms | p50: {p50:.3} ms | p95: {p95:.3} ms | p99: {p99:.3} ms");

    assert!(
        p95 < 5.0,
        "SLO violated: p95 latency {p95:.3} ms exceeded 5.0 ms target"
    );
    println!("  SLO (< 5.0 ms P95): PASS");
}
