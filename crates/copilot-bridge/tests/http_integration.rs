use copilot_bridge::{CopilotEngine, HttpServerConfig, serve_http};
use copilot_core::{BeatGridData, CamelotKey, CamelotMode, TrackAnalysis, TrackMeta};
use copilot_store::Store;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

fn send_http(addr: &str, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).expect("connect to bridge");
    stream.write_all(request.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    resp
}

#[test]
fn http_bridge_health_and_deck_update_roundtrip() {
    let store = Store::open_in_memory().unwrap();
    for (i, bpm, key, eng) in [
        (1, 124.0, (8, CamelotMode::A), 0.50),
        (2, 125.0, (9, CamelotMode::A), 0.65),
    ] {
        let id = store
            .upsert_track(&TrackMeta {
                id: 0,
                path: format!("/music/t{i}.wav"),
                file_size: 1000,
                mtime_epoch: 1,
                content_hash: None,
                title: Some(format!("Track {i}")),
                artist: Some("Tester".into()),
                album: None,
                genre: None,
                duration_sec: Some(200.0),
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
                    beats: vec![0.0, 0.48, 0.96, 1.44],
                    downbeats: vec![0.0, 1.92, 3.84],
                    bars: vec![0.0, 1.92, 3.84],
                },
                waveform: None,
                energy_global: eng,
                vibe_vec: vec![eng, 0.4, 0.3, 0.2],
            })
            .unwrap();
    }

    // Grab an ephemeral free port
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = probe.local_addr().unwrap().to_string();
    drop(probe);

    let bind_addr = addr.clone();
    let engine = CopilotEngine::new(store).unwrap();
    thread::spawn(move || {
        let _ = serve_http(engine, HttpServerConfig { bind_addr });
    });

    // Give listener a moment to bind
    thread::sleep(Duration::from_millis(60));

    let health = send_http(
        &addr,
        "GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert!(health.contains("200 OK"), "unexpected health: {health}");
    assert!(
        health.contains(r#""tracks":2"#),
        "unexpected body: {health}"
    );

    let payload = r#"{"deck_id":1,"track_id":1,"position_sec":1.0,"bpm_current":124.0,"key_camelot":{"number":8,"mode":"A"},"next_downbeat_sec":null,"bars_remaining_to_outro":16,"is_playing":true}"#;
    let post_req = format!(
        "POST /api/v1/deck HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    let deck_resp = send_http(&addr, &post_req);
    assert!(
        deck_resp.contains("200 OK"),
        "unexpected deck resp: {deck_resp}"
    );
    assert!(
        deck_resp.contains("Track 2"),
        "missing recommendation: {deck_resp}"
    );
    assert!(
        deck_resp.contains("next_downbeat_sec"),
        "missing countdown: {deck_resp}"
    );
}
