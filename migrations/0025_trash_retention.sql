-- Configurable automatic trash retention periods (v1 §9.3).
-- A trashed performance is automatically purged only strictly after BOTH:
--   1. trashed_at + trash_retention_days
--   2. planned_start_at + trash_planned_retention_days (ignored when NULL)
-- i.e. only after the later of the two thresholds.

ALTER TABLE site_settings ADD COLUMN trash_retention_days INTEGER NOT NULL DEFAULT 30;
ALTER TABLE site_settings ADD COLUMN trash_planned_retention_days INTEGER NOT NULL DEFAULT 30;
