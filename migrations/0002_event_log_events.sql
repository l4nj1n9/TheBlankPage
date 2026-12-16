-- Event log storage (Phase 2). Append-only per (log_id, seq).
CREATE TABLE IF NOT EXISTS event_log_events (
    log_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    t_ms INTEGER NOT NULL,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    recorded_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (log_id, seq)
);

CREATE INDEX IF NOT EXISTS idx_event_log_events_log_id_seq
    ON event_log_events (log_id, seq);
