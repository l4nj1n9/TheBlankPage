-- Performance visibility (own preference). Public/private is decided per performance.
ALTER TABLE performances ADD COLUMN visibility TEXT NOT NULL DEFAULT 'private';
