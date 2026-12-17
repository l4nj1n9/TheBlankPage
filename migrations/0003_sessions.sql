-- Sessions (Phase 6)
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL,
    start_at TEXT NULL,
    end_at TEXT NULL,
    duration_seconds INTEGER NULL,
    target_type TEXT NULL,
    target_value INTEGER NULL,
    end_mandatory INTEGER NOT NULL DEFAULT 0,
    show_spectator_count INTEGER NOT NULL DEFAULT 1,
    log_id TEXT NOT NULL UNIQUE,
    actual_started_at TEXT NULL,
    actual_ended_at TEXT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_sessions_status ON sessions(status);
CREATE INDEX IF NOT EXISTS idx_sessions_start_at ON sessions(start_at);
