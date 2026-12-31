-- Spec v1 §8.1/§8.2: author-only push subscriptions (distinct from public reader push
-- subscriptions so author auto-start/opening failure alerts never reach spectators),
-- deduplicated auto-start failure alerts, and configurable upcoming-hero lead time.

ALTER TABLE push_subscriptions ADD COLUMN is_author INTEGER NOT NULL DEFAULT 0;
ALTER TABLE performances ADD COLUMN auto_start_alerted_at TEXT;
ALTER TABLE site_settings ADD COLUMN upcoming_hero_lead_minutes INTEGER NOT NULL DEFAULT 15;

CREATE INDEX IF NOT EXISTS idx_push_subscriptions_author ON push_subscriptions(is_author);
