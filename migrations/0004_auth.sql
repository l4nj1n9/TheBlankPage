-- Minimal single-author auth (A1).
CREATE TABLE IF NOT EXISTS author (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    email TEXT NOT NULL,
    public_name TEXT NOT NULL,
    site_name TEXT NOT NULL DEFAULT 'The Blank Page',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE IF NOT EXISTS author_sessions (
    token TEXT PRIMARY KEY,
    author_id TEXT NOT NULL REFERENCES author(id),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    expires_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_author_sessions_author_id ON author_sessions(author_id);
