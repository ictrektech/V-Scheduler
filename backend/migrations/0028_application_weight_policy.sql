ALTER TABLE vrs_backend_deployments ADD COLUMN weight_reconfiguring boolean NOT NULL DEFAULT false;
ALTER TABLE vrs_backend_executor_bindings ADD COLUMN weights_ready boolean NOT NULL DEFAULT true;
ALTER TABLE vrs_ollama_nodes ADD COLUMN weight_reconfiguring boolean NOT NULL DEFAULT false;
