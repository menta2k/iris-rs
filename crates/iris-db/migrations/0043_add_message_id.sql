-- Mail without a Message-ID gets one, as a setting of the whole cluster (spec 036).
ALTER TABLE global_settings
    ADD COLUMN add_message_id boolean NOT NULL DEFAULT false;
