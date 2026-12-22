-- 0032 belongs to the compute agents preview. Preserve its registrations on
-- upgrade and provide the same destination for backups restored on clean hosts.
CREATE TABLE IF NOT EXISTS vrs_compute_agents (
    target_id TEXT PRIMARY KEY,
    node_id TEXT NOT NULL UNIQUE,
    enrollment_id TEXT REFERENCES vrs_enrollments(id),
    state TEXT NOT NULL CHECK (state IN ('deploying','waiting','approved','ready','failed')),
    last_error TEXT,
    retry_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
