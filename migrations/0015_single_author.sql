-- Enforce single-author installation even under concurrent setup requests.
CREATE UNIQUE INDEX IF NOT EXISTS idx_author_singleton ON author(1);
