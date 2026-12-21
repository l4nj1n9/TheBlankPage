-- Editorial model (Work / Text / Revision) aligned with specification/EDITORIAL_MODEL_AND_LIFECYCLE.md

CREATE TABLE IF NOT EXISTS works (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    visibility TEXT NOT NULL DEFAULT 'private', -- public | private (own preference)
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    deleted_at TEXT NULL,
    deleted_by_parent_id TEXT NULL
);

CREATE INDEX IF NOT EXISTS idx_works_deleted_at ON works(deleted_at);
CREATE INDEX IF NOT EXISTS idx_works_visibility ON works(visibility);

CREATE TABLE IF NOT EXISTS texts (
    id TEXT PRIMARY KEY,
    work_id TEXT NOT NULL REFERENCES works(id),
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    visibility TEXT NOT NULL DEFAULT 'private', -- own preference
    sort_order INTEGER NOT NULL DEFAULT 0,
    current_revision_id TEXT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    deleted_at TEXT NULL,
    deleted_by_parent_id TEXT NULL
);

CREATE INDEX IF NOT EXISTS idx_texts_work_id ON texts(work_id);
CREATE INDEX IF NOT EXISTS idx_texts_work_order ON texts(work_id, sort_order);
CREATE INDEX IF NOT EXISTS idx_texts_deleted_at ON texts(deleted_at);

CREATE TABLE IF NOT EXISTS revisions (
    id TEXT PRIMARY KEY,
    text_id TEXT NOT NULL REFERENCES texts(id),
    content_text TEXT NOT NULL DEFAULT '',
    content_len INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL, -- performance | manual
    performance_id TEXT NULL REFERENCES performances(id),
    visibility TEXT NOT NULL DEFAULT 'private', -- own preference
    is_current INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    deleted_at TEXT NULL,
    deleted_by_parent_id TEXT NULL
);

CREATE INDEX IF NOT EXISTS idx_revisions_text_id ON revisions(text_id);
CREATE INDEX IF NOT EXISTS idx_revisions_text_created ON revisions(text_id, created_at);
CREATE INDEX IF NOT EXISTS idx_revisions_deleted_at ON revisions(deleted_at);
CREATE INDEX IF NOT EXISTS idx_revisions_performance_id ON revisions(performance_id);

-- Link performances to texts (nullable during transition; Phase 2 enforces in code).
ALTER TABLE performances ADD COLUMN text_id TEXT NULL REFERENCES texts(id);
CREATE INDEX IF NOT EXISTS idx_performances_text_id ON performances(text_id);

-- Global default for new revision visibility: inherit_text | private
ALTER TABLE site_settings ADD COLUMN new_revision_default_visibility TEXT NOT NULL DEFAULT 'inherit_text';
