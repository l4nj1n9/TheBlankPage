CREATE TABLE IF NOT EXISTS site_settings (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  smtp_host TEXT NOT NULL DEFAULT '',
  smtp_port INTEGER NOT NULL DEFAULT 587,
  smtp_username TEXT NOT NULL DEFAULT '',
  smtp_password TEXT NOT NULL DEFAULT '',
  smtp_from TEXT NOT NULL DEFAULT '',
  smtp_tls TEXT NOT NULL DEFAULT 'starttls', -- starttls | tls | none
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
INSERT OR IGNORE INTO site_settings (id) VALUES (1);

ALTER TABLE subscriptions ADD COLUMN unsubscribe_token TEXT;
CREATE INDEX IF NOT EXISTS idx_subscriptions_unsub_token ON subscriptions(unsubscribe_token);
