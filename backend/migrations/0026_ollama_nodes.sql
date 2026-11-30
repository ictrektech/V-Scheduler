CREATE TABLE vrs_ollama_nodes (
    node_id text PRIMARY KEY,
    owner text NOT NULL UNIQUE,
    name text NOT NULL,
    host text NOT NULL,
    profile text NOT NULL,
    images jsonb NOT NULL,
    state text NOT NULL CHECK (state IN ('pending','ready','failed','removing','removed','remove_failed')),
    placement text CHECK (placement IN ('managed','existing')),
    nfs boolean NOT NULL DEFAULT false,
    delete_weights boolean NOT NULL DEFAULT false,
    last_error text,
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE vrs_ollama_node_transfers (
    id text PRIMARY KEY,
    node_id text NOT NULL REFERENCES vrs_ollama_nodes(node_id),
    source text NOT NULL CHECK (source IN ('hf','ms','ollama')),
    model_id text NOT NULL,
    method text NOT NULL CHECK (method IN ('nfs','ssh')),
    state text NOT NULL CHECK (state IN ('queued','running','succeeded','failed')),
    bytes_received bigint NOT NULL DEFAULT 0,
    bytes_total bigint,
    error text,
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX vrs_ollama_node_one_transfer
ON vrs_ollama_node_transfers(node_id) WHERE state IN ('queued','running');
