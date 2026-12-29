-- Durable outbound email queue (transactional outbox pattern):
-- rows are persisted before any SMTP attempt, deleted once delivered, and
-- retried with exponential backoff on transient failures.
CREATE TABLE IF NOT EXISTS mail_queue (
    id TEXT PRIMARY KEY,
    to_email TEXT NOT NULL,
    subject TEXT NOT NULL,
    body TEXT NOT NULL,
    unsubscribe_url TEXT,
    created_at TEXT NOT NULL,
    next_attempt_at TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT NOT NULL DEFAULT ''
);

CREATE INDEX IF NOT EXISTS idx_mail_queue_due
    ON mail_queue(next_attempt_at, attempts);
