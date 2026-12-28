-- Spec 027: where mail goes that no routing rule matches. NULL in both: the address of the machine.
ALTER TABLE global_settings
    ADD COLUMN default_vmta_id uuid REFERENCES vmtas (id),
    ADD COLUMN default_vmta_group_id uuid REFERENCES vmta_groups (id),
    ADD CONSTRAINT one_default_route CHECK (num_nonnulls(default_vmta_id, default_vmta_group_id) <= 1);
