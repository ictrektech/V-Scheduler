-- Automatically provisioned compute Agents for SSH application backends.
-- The enrollment token itself is never stored here; the Agent config lives on
-- the target host and is managed by scheduler-node-manager.
CREATE TABLE vrs_compute_agents (
 target_id TEXT PRIMARY KEY,
 node_id TEXT NOT NULL UNIQUE,
 enrollment_id TEXT REFERENCES vrs_enrollments(id),
 state TEXT NOT NULL CHECK(state IN ('deploying','waiting','approved','ready','failed')),
 last_error TEXT,
 retry_at TIMESTAMPTZ NOT NULL DEFAULT now(),
 created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
 updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
