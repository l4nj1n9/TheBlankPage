-- Separate single-use confirmation tokens from unsubscribe tokens so that:
-- - knowing a confirmation link never lets someone unsubscribe;
-- - knowing an unsubscribe link never lets someone confirm a subscription;
-- - a confirmation token can be consumed (cleared) after use or expiry.
ALTER TABLE subscriptions ADD COLUMN confirm_token TEXT;

UPDATE subscriptions
SET confirm_token = 'ct_' || lower(hex(randomblob(24)))
WHERE confirmed = 0 AND unsubscribed_at IS NULL;

CREATE UNIQUE INDEX IF NOT EXISTS idx_subscriptions_confirm_token
    ON subscriptions(confirm_token)
    WHERE confirm_token IS NOT NULL;
