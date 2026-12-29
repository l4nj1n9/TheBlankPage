-- Deduplicate active subscriptions before enforcing uniqueness (keep latest row).
DELETE FROM subscriptions
WHERE unsubscribed_at IS NULL
  AND rowid NOT IN (
      SELECT MAX(rowid)
      FROM subscriptions
      WHERE unsubscribed_at IS NULL
      GROUP BY email, kind, COALESCE(performance_id, '')
  );

-- At most one active subscription per (email, kind, performance_id); historical
-- unsubscribed rows may coexist.
CREATE UNIQUE INDEX IF NOT EXISTS idx_subscriptions_active_unique
    ON subscriptions(email, kind, COALESCE(performance_id, ''))
    WHERE unsubscribed_at IS NULL;
