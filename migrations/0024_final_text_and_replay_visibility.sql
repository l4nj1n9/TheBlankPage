-- Independent public controls on past performances (v1 §9.4):
-- `final_text_published` gates reading the final text; `replay_public` gates
-- event-log/snapshot/replay access. They never affect each other, and both are
-- overridden by the performance's own publication state (`published`/`visibility`)
-- and trash status. Both only apply to `completed` performances; active live
-- spectating is governed by performance publication alone.
--
-- Default for existing and newly completed performances is public-visible (when
-- the performance itself is public), matching v1 §5.3; new performances start at
-- 0 and are set to 1 when `end_performance` completes them.

UPDATE performances
SET final_text_published = 1,
    replay_public = 1
WHERE status = 'completed';
