-- Periodic session token rotation with a short grace window for in-flight requests.
-- Absolute expiry (expires_at, 7 days after login) is never extended by rotation.

ALTER TABLE author_sessions ADD COLUMN rotated_at TEXT NOT NULL DEFAULT '';
ALTER TABLE author_sessions ADD COLUMN prev_token TEXT NULL;
ALTER TABLE author_sessions ADD COLUMN prev_token_expires_at TEXT NULL;

UPDATE author_sessions SET rotated_at = created_at WHERE rotated_at = '';

CREATE INDEX IF NOT EXISTS idx_author_sessions_prev_token ON author_sessions(prev_token);
