-- Older automatic executor definitions predate optional CV budgets. Reproduce
-- Resources' serde defaults so strict JSON equality still protects operator edits.
-- Preserve state/version: auto-retirement evidence refers to that exact version.
UPDATE vrs_executor_settings
SET definition = jsonb_set(
    definition, '{resources}',
    '{"codec_slots":0,"npu_slots":0,"input_bandwidth_mbps":0}'::jsonb
        || (definition->'resources')
)
WHERE (starts_with(id, 'app-auto-') OR starts_with(id, 'app-gateway-'))
  AND definition->>'id' = id
  AND jsonb_typeof(definition->'resources') = 'object'
  AND NOT ((definition->'resources') ?& ARRAY['codec_slots','npu_slots','input_bandwidth_mbps']);
