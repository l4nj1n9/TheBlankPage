CREATE TABLE IF NOT EXISTS password_reset_tokens (
  token TEXT PRIMARY KEY,
  author_id TEXT NOT NULL REFERENCES author(id),
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  used_at TEXT NULL
);
CREATE INDEX IF NOT EXISTS idx_password_reset_author ON password_reset_tokens(author_id);
