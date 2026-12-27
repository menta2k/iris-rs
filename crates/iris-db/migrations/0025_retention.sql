-- Retention compresses old mail records, and those have no index on kumo_id. So
-- look only near the event's own time, which is the same if it arrives again.
-- The version without a time stays for nodes that are not upgraded yet.
CREATE FUNCTION mail_record_is_new(event_id text, at timestamptz) RETURNS boolean
LANGUAGE plpgsql VOLATILE AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(hashtextextended(concat_ws(':', current_schema(), 'mail', event_id), 0));
    RETURN NOT EXISTS (
        SELECT 1 FROM mail_records
        WHERE kumo_id = event_id
          AND occurred_at BETWEEN at - interval '1 day' AND at + interval '1 day');
END $$;

-- 0024 looked at mail records only. Other old data needs the confirmation too.
UPDATE retention_state SET confirmed_at = NULL
WHERE last_run_at IS NULL AND (
    EXISTS (SELECT 1 FROM audit_entries)
    OR EXISTS (SELECT 1 FROM worker_error_logs)
    OR EXISTS (SELECT 1 FROM rspamd_filter_results));
