-- v1 §8.3 dashboard metrics & DATA_MODEL.md PerformanceSample / SpectatorVisit.
-- Raw visitor tokens are never stored: only a per-performance domain-separated
-- SHA-256 hash of the random cookie token is persisted.

CREATE TABLE IF NOT EXISTS performance_samples (
    id TEXT PRIMARY KEY,
    performance_id TEXT NOT NULL,
    t_ms INTEGER NOT NULL DEFAULT 0,
    sampled_at TEXT NOT NULL,
    word_count INTEGER NOT NULL DEFAULT 0,
    character_count INTEGER NOT NULL DEFAULT 0,
    character_count_without_whitespace INTEGER NOT NULL DEFAULT 0,
    concurrent_spectators INTEGER NOT NULL DEFAULT 0,
    unique_spectators INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_performance_samples_perf_t
    ON performance_samples(performance_id, t_ms);

CREATE TABLE IF NOT EXISTS spectator_visits (
    id TEXT PRIMARY KEY,
    performance_id TEXT NOT NULL,
    visitor_token_hash TEXT NOT NULL,
    first_seen_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    visit_kind TEXT NOT NULL CHECK (visit_kind IN ('live', 'replay', 'final_text')),
    UNIQUE (performance_id, visitor_token_hash, visit_kind)
);

CREATE INDEX IF NOT EXISTS idx_spectator_visits_perf_kind
    ON spectator_visits(performance_id, visit_kind);

CREATE INDEX IF NOT EXISTS idx_spectator_visits_last_seen
    ON spectator_visits(last_seen_at);

-- Non-personal aggregate counters so unique/peak statistics survive the
-- 12-month retention purge of pseudonymous spectator_visits rows.
CREATE TABLE IF NOT EXISTS performance_metrics_totals (
    performance_id TEXT PRIMARY KEY,
    peak_concurrent INTEGER NOT NULL DEFAULT 0,
    unique_live INTEGER NOT NULL DEFAULT 0,
    readers INTEGER NOT NULL DEFAULT 0,
    replay_viewers INTEGER NOT NULL DEFAULT 0
);
