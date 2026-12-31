-- v1 §12 / AUTHORING_AND_REPLAY §6: monotonic per-author client sequence number
-- for gap detection, duplicate detection and reconnect recovery.
ALTER TABLE event_log_events ADD COLUMN client_seq INTEGER;

CREATE INDEX IF NOT EXISTS idx_event_log_events_client_seq
    ON event_log_events(log_id, client_seq);
