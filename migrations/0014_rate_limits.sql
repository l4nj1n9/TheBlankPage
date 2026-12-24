-- Durable rate-limit buckets (survive restarts).
CREATE TABLE IF NOT EXISTS rate_limits (
    bucket TEXT PRIMARY KEY,
    hits INTEGER NOT NULL DEFAULT 0,
    window_started_at INTEGER NOT NULL -- unix epoch ms
);

CREATE INDEX IF NOT EXISTS idx_rate_limits_window_started_at ON rate_limits(window_started_at);
