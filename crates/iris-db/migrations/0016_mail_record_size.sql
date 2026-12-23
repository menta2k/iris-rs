-- Capture the message size that KumoMTA already reports in its log records
-- (`size`, bytes). Nullable: older rows and records without a size stay NULL.
-- Powers the dashboard size histogram and size drill-downs.
ALTER TABLE mail_records ADD COLUMN IF NOT EXISTS size_bytes bigint;
