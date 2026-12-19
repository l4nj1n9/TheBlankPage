CREATE TABLE IF NOT EXISTS subscriptions (
    id TEXT PRIMARY KEY,
    email TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'all', -- all | performance
    performance_id TEXT NULL,
    created_at TEXT NOT NULL,
    confirmed INTEGER NOT NULL DEFAULT 0,
    unsubscribed_at TEXT NULL
);
CREATE INDEX IF NOT EXISTS idx_subscriptions_email ON subscriptions(email);
