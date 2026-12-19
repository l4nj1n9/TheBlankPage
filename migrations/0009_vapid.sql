ALTER TABLE site_settings ADD COLUMN vapid_public TEXT NOT NULL DEFAULT '';
ALTER TABLE site_settings ADD COLUMN vapid_private TEXT NOT NULL DEFAULT '';
