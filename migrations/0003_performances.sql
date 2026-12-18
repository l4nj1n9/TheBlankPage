-- Performances (realigned to specification)
CREATE TABLE IF NOT EXISTS performances (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL,
    planned_start_at TEXT NULL,
    planned_duration_seconds INTEGER NULL,
    target_kind TEXT NULL, -- words | characters | NULL
    target_value INTEGER NULL,
    published INTEGER NOT NULL DEFAULT 0,
    start_at_time INTEGER NOT NULL DEFAULT 0,
    end_at_scheduled_time INTEGER NOT NULL DEFAULT 0,
    cancel_message TEXT NULL,
    actual_started_at TEXT NULL,
    actual_ended_at TEXT NULL,
    final_text TEXT NULL,
    final_text_published INTEGER NOT NULL DEFAULT 0,
    replay_public INTEGER NOT NULL DEFAULT 0,
    show_spectator_count INTEGER NOT NULL DEFAULT 1,
    log_id TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    trashed_at TEXT NULL,
    state_before_trash TEXT NULL
);

CREATE INDEX IF NOT EXISTS idx_performances_status ON performances(status);
CREATE INDEX IF NOT EXISTS idx_performances_planned_start_at ON performances(planned_start_at);
CREATE INDEX IF NOT EXISTS idx_performances_published ON performances(published);
