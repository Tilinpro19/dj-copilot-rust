use crate::engine::{CopilotEngine, FeedbackRequest, TransitionRequest};
use copilot_core::{DeckState, EnergyMode};
use serde::Deserialize;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct HttpServerConfig {
    pub bind_addr: String,
}

impl Default for HttpServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1:7878".to_string(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct ModeRequest {
    energy_mode: EnergyMode,
    open_format: Option<bool>,
}

/// Runs a lightweight, dependency-free local HTTP/1.1 JSON bridge for UI clients or scripts.
pub fn serve_http(engine: CopilotEngine, cfg: HttpServerConfig) -> std::io::Result<()> {
    let listener = TcpListener::bind(&cfg.bind_addr)?;
    let shared = Arc::new(Mutex::new(engine));
    println!("copilot-bridge listening on http://{}", cfg.bind_addr);

    for stream in listener.incoming() {
        match stream {
            Ok(mut stream) => {
                let engine_ref = Arc::clone(&shared);
                handle_connection(&mut stream, &engine_ref);
            }
            Err(e) => eprintln!("bridge accept error: {e}"),
        }
    }
    Ok(())
}

fn handle_connection(stream: &mut TcpStream, engine: &Arc<Mutex<CopilotEngine>>) {
    let Ok(cloned) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(cloned);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
        return;
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line == "\r\n" || line == "\n" || line.is_empty()
        {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = v.trim().parse().unwrap_or(0);
        }
    }

    let mut body = vec![0u8; content_length.min(1024 * 1024)];
    if !body.is_empty() && reader.read_exact(&mut body).is_err() {
        write_json(stream, 400, r#"{"error":"incomplete request body"}"#);
        return;
    }

    let (status, content_type, resp_body) = match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => (
            200,
            "text/html; charset=utf-8",
            include_str!("ui.html").to_string(),
        ),
        ("GET", "/health") => {
            let guard = engine.lock().unwrap();
            (
                200,
                "application/json",
                format!(r#"{{"status":"ok","tracks":{}}}"#, guard.library_size()),
            )
        }
        ("GET", "/api/v1/tracks") => {
            let guard = engine.lock().unwrap();
            let list = guard.list_tracks();
            (
                200,
                "application/json",
                serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()),
            )
        }
        ("GET", "/api/v1/state") => {
            let guard = engine.lock().unwrap();
            let snap = guard.current_snapshot();
            (
                200,
                "application/json",
                serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into()),
            )
        }
        ("POST", "/api/v1/deck") => match serde_json::from_slice::<DeckState>(&body) {
            Ok(deck) => {
                let mut guard = engine.lock().unwrap();
                match guard.update_deck_state(deck) {
                    Ok(snap) => (
                        200,
                        "application/json",
                        serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into()),
                    ),
                    Err(e) => (
                        404,
                        "application/json",
                        format!(r#"{{"error":{:?}}}"#, e.to_string()),
                    ),
                }
            }
            Err(e) => (
                400,
                "application/json",
                format!(r#"{{"error":{:?}}}"#, e.to_string()),
            ),
        },
        ("POST", "/api/v1/mode") => match serde_json::from_slice::<ModeRequest>(&body) {
            Ok(req) => {
                let mut guard = engine.lock().unwrap();
                guard.set_energy_mode(req.energy_mode);
                if let Some(of) = req.open_format {
                    guard.set_open_format(of);
                }
                (
                    200,
                    "application/json",
                    r#"{"status":"updated"}"#.to_string(),
                )
            }
            Err(e) => (
                400,
                "application/json",
                format!(r#"{{"error":{:?}}}"#, e.to_string()),
            ),
        },
        ("POST", "/api/v1/feedback") => match serde_json::from_slice::<FeedbackRequest>(&body) {
            Ok(req) => {
                let mut guard = engine.lock().unwrap();
                match guard.record_feedback(req) {
                    Ok(()) => (
                        200,
                        "application/json",
                        r#"{"status":"recorded"}"#.to_string(),
                    ),
                    Err(e) => (
                        500,
                        "application/json",
                        format!(r#"{{"error":{:?}}}"#, e.to_string()),
                    ),
                }
            }
            Err(e) => (
                400,
                "application/json",
                format!(r#"{{"error":{:?}}}"#, e.to_string()),
            ),
        },
        ("POST", "/api/v1/transition") => {
            match serde_json::from_slice::<TransitionRequest>(&body) {
                Ok(req) => {
                    let mut guard = engine.lock().unwrap();
                    match guard.record_transition(req) {
                        Ok(()) => (
                            200,
                            "application/json",
                            r#"{"status":"recorded"}"#.to_string(),
                        ),
                        Err(e) => (
                            500,
                            "application/json",
                            format!(r#"{{"error":{:?}}}"#, e.to_string()),
                        ),
                    }
                }
                Err(e) => (
                    400,
                    "application/json",
                    format!(r#"{{"error":{:?}}}"#, e.to_string()),
                ),
            }
        }
        ("POST", "/api/v1/reload") => {
            let mut guard = engine.lock().unwrap();
            match guard.reload_library() {
                Ok(n) => (
                    200,
                    "application/json",
                    format!(r#"{{"status":"reloaded","tracks":{n}}}"#),
                ),
                Err(e) => (
                    500,
                    "application/json",
                    format!(r#"{{"error":{:?}}}"#, e.to_string()),
                ),
            }
        }
        _ => (
            404,
            "application/json",
            r#"{"error":"not found"}"#.to_string(),
        ),
    };

    write_response(stream, status, content_type, &resp_body);
}

fn write_json(stream: &mut TcpStream, status: u16, body: &str) {
    write_response(stream, status, "application/json", body);
}

fn write_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Internal Server Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}
