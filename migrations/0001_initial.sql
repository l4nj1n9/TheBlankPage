-- Initial baseline migration.
-- Session/event schema will be added in later phases.
CREATE TABLE IF NOT EXISTS _migrations_baseline (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
