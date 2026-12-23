-- Deletion context for performances trashed via their parent work/text.
ALTER TABLE performances ADD COLUMN deleted_by_parent_id TEXT NULL;
CREATE INDEX IF NOT EXISTS idx_performances_deleted_by_parent_id ON performances(deleted_by_parent_id);
