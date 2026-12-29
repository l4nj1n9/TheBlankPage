-- Spec §7.1/§7.2/§7.4: when a work or text is moved to the trash, its associated
-- performances move to the trash too, and restoring the parent only restores
-- performances that were trashed via that parent (never ones trashed independently).
ALTER TABLE performances ADD COLUMN trashed_by_parent_id TEXT NULL;

CREATE INDEX IF NOT EXISTS idx_performances_trashed_by_parent
    ON performances(trashed_by_parent_id);

CREATE INDEX IF NOT EXISTS idx_performances_text_id
    ON performances(text_id);
