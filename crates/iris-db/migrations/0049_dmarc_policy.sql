-- The policy a domain published when a DMARC report was made. The period of a report
-- (date_begin, date_end) has had its columns since 0005; they are filled from now on.
ALTER TABLE dmarc_reports
    ADD COLUMN policy_p   text,
    ADD COLUMN policy_pct integer;

-- The statistics count by the day the period began.
CREATE INDEX dmarc_reports_begin_idx ON dmarc_reports ((COALESCE(date_begin, received_at)));
