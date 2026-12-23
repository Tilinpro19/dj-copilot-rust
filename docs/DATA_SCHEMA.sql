-- Esquema SQLite inicial para DJ Copilot Rust (v1)
-- Recomendación de conexión:
--   PRAGMA journal_mode = WAL;
--   PRAGMA synchronous = NORMAL;
--   PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS tracks (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    path            TEXT NOT NULL UNIQUE,
    file_size       INTEGER NOT NULL,
    mtime_epoch     INTEGER NOT NULL,
    content_hash    TEXT,
    title           TEXT,
    artist          TEXT,
    album           TEXT,
    genre           TEXT,
    duration_sec    REAL,
    created_at      INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at      INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX IF NOT EXISTS idx_tracks_path ON tracks(path);

CREATE TABLE IF NOT EXISTS track_analysis (
    track_id            INTEGER PRIMARY KEY,
    analyzer_version    TEXT NOT NULL,          -- ej: "stratum-dsp-2.2.0"
    bpm                 REAL,
    bpm_confidence      REAL,
    musical_key         TEXT,                   -- ej: "A minor"
    camelot_key         TEXT,                   -- ej: "8A"
    key_confidence      REAL,
    grid_stability      REAL,
    flags_json          TEXT NOT NULL DEFAULT '[]', -- ej: ["WeakTonality"]
    beat_grid_json      TEXT,                   -- { beats, downbeats, bars }
    waveform_json       TEXT,                   -- resumen peak/rms/low/mid/high
    energy_global       REAL,                   -- 0.0..1.0
    vibe_vec_blob       BLOB,                   -- vector f32 little-endian normalizado
    analyzed_at         INTEGER NOT NULL DEFAULT (unixepoch()),
    FOREIGN KEY (track_id) REFERENCES tracks(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_analysis_bpm ON track_analysis(bpm);
CREATE INDEX IF NOT EXISTS idx_analysis_camelot ON track_analysis(camelot_key);
CREATE INDEX IF NOT EXISTS idx_analysis_energy ON track_analysis(energy_global);

CREATE TABLE IF NOT EXISTS track_segments (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    track_id        INTEGER NOT NULL,
    label           TEXT NOT NULL,              -- intro | build | drop | break | outro
    start_sec       REAL NOT NULL,
    end_sec         REAL NOT NULL,
    bar_start       INTEGER,
    bar_end         INTEGER,
    energy_avg      REAL,
    FOREIGN KEY (track_id) REFERENCES tracks(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_segments_track ON track_segments(track_id, start_sec);

CREATE TABLE IF NOT EXISTS sessions (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    name            TEXT,
    energy_mode     TEXT NOT NULL DEFAULT 'hold', -- build | hold | cooldown
    started_at      INTEGER NOT NULL DEFAULT (unixepoch()),
    ended_at        INTEGER
);

CREATE TABLE IF NOT EXISTS transition_history (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id      INTEGER,
    from_track_id   INTEGER NOT NULL,
    to_track_id     INTEGER NOT NULL,
    recipe_bars     INTEGER,
    recipe_kind     TEXT,
    rating          INTEGER,                    -- -1 (malo), 0 (neutro), 1 (bueno)
    played_at       INTEGER NOT NULL DEFAULT (unixepoch()),
    FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE SET NULL,
    FOREIGN KEY (from_track_id) REFERENCES tracks(id) ON DELETE CASCADE,
    FOREIGN KEY (to_track_id) REFERENCES tracks(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_transitions_from ON transition_history(from_track_id);
CREATE INDEX IF NOT EXISTS idx_transitions_pair ON transition_history(from_track_id, to_track_id);

CREATE TABLE IF NOT EXISTS user_feedback (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id      INTEGER,
    from_track_id   INTEGER NOT NULL,
    suggested_id    INTEGER NOT NULL,
    action          TEXT NOT NULL,              -- accepted | dismissed | skipped
    score_at_time   REAL,
    created_at      INTEGER NOT NULL DEFAULT (unixepoch()),
    FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE SET NULL,
    FOREIGN KEY (from_track_id) REFERENCES tracks(id) ON DELETE CASCADE,
    FOREIGN KEY (suggested_id) REFERENCES tracks(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_feedback_from_suggested
    ON user_feedback(from_track_id, suggested_id);
