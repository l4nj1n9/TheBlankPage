-- Event log v2 (append-only). Authoritative server order by (log_id, seq).
CREATE TABLE IF NOT EXISTS event_log_events (
    log_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    event_id TEXT NOT NULL,
    schema_version INTEGER NOT NULL NOT NULL DEFAULT 2,
    server_ts_ms INTEGER NOT NULL,
    client_ts_ms INTEGER NULL,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    recorded_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (log_id, seq),
    UNIQUE (log_id, event_id)
);

CREATE INDEX IF NOT EXISTS idx_event_log_events_log_id ON event_log_events(log_id);

-- Periodic snapshots for replay/seek recovery.
CREATE TABLE IF NOT EXISTS performance_snapshots (
    id TEXT PRIMARY KEY,
    log_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    schema_version INTEGER NOT NULL DEFAULT 2,
    server_ts_ms INTEGER NOT NULL,
    document_text TEXT NOT NULL,
    cursor_pos INTEGER NULL,
    selection_json TEXT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (log_id, seq)
);

CREATE INDEX IF NOT EXISTS idx_performance_snapshots_log_id_seq ON performance_snapshots(log_id, seq);
