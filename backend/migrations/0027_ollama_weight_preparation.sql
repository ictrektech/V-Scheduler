ALTER TABLE vrs_ollama_node_transfers DROP CONSTRAINT vrs_ollama_node_transfers_method_check;
ALTER TABLE vrs_ollama_node_transfers ADD CONSTRAINT vrs_ollama_node_transfers_method_check
    CHECK (method IN ('download', 'nfs', 'ssh'));
ALTER TABLE vrs_ollama_node_transfers ADD COLUMN progress double precision;
