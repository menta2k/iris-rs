-- Sending limits counted over all nodes, as a setting of the whole cluster (spec 028).
ALTER TABLE global_settings
    ADD COLUMN cluster_throttles boolean NOT NULL DEFAULT false;
