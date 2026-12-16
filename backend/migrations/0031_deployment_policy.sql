-- One policy per approved executor binding, never shared by model name.
ALTER TABLE vrs_backend_executor_bindings
    ADD COLUMN resource_override JSONB,
    ADD COLUMN direct_override BOOLEAN;
CREATE INDEX IF NOT EXISTS vrs_tasks_executor_history
    ON vrs_tasks ((body->'executor'->>'id'), created_at DESC) WHERE deleted_at IS NULL;
