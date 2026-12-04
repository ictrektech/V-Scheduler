import {CAPABILITIES} from './model-options.js';
const capabilityLabels=Object.fromEntries(CAPABILITIES);
// Presentation only: retain every model, upstream identity and existing API contract.
export function sourceLabel(source) {
  return ({api: '外部上游', registered: '主动注册', 'v-scheduler': 'V-Scheduler',
    'v-voice': 'V-Voice', 'image-studio': 'Image Studio', 'ml-server': 'ML Server',
    'ollama-node': '分节点后端', auto: '内置路由', 'v-sub': 'V-Sub', 'v-music': 'V-Music',
    'video-structure': '视频结构化', 'model-hub': 'Model Hub', modelinfer: 'ModelInfer'})[source] || source || '其他来源';
}

function endpointRoot(value) {
  return (value || '').replace(/\/+$/, '').replace(/\/v1$/, '');
}

export function catalogNodes(inventory = {}, deployments = [], configured = [], runtimeDeployments = []) {
  const nodes = new Map(configured.map(node => [node.id, {...node, name: node.display_name || node.vos_node?.display_name}]));
  for (const node of inventory.items || []) nodes.set(node.id, node);
  for (const node of inventory.cluster_nodes || []) {
    nodes.set(node.id, nodes.get(node.ssh_node_id) || node);
  }
  const primary = nodes.get(inventory.primary_node_id) || nodes.get(configured.find(node => node.primary)?.id) ||
    (inventory.cluster_nodes || []).find(node => node.role === 'primary');
  const byEndpoint = new Map(deployments.filter(row => row.endpoint && row.state === 'running')
    .map(row => [endpointRoot(row.endpoint), row]));
  const byUpstream = new Map(runtimeDeployments.map(row => [`modelinfer-${row.id}`, row]));
  return {nodes, primary, byEndpoint, byUpstream};
}

function appName(appId) {
  return appId?.startsWith('com.ictrek.') ? appId.slice('com.ictrek.'.length) : appId;
}

function sharedCatalogGroup(upstream, context) {
  if (upstream.source === 'ollama-node' ||
      (upstream.source === 'v-scheduler' && upstream.id.startsWith('v-scheduler/ollama-'))) {
    return {key: 'family:ollama', name: 'Ollama'};
  }
  const engine = context.byUpstream.get(upstream.id)?.engine?.trim();
  if (engine) {
    const key = engine.toLowerCase();
    return {key: `family:${key}`, name: ({ollama: 'Ollama', vllm: 'vLLM', sglang: 'SGLang'})[key] || engine};
  }
  const deployment = context.byEndpoint.get(endpointRoot(upstream.base_url));
  const registeredApp = upstream.app_id || (upstream.owner?.startsWith('com.ictrek.') ? upstream.owner : '');
  const legacyLens = ['api', 'registered'].includes(upstream.source) &&
    /^(v-lens-ocr(?:-.+)?|v-lens-managed-ocr)$/.test(upstream.name || '');
  const app = legacyLens ? 'v-lens' : appName(deployment?.app_id || registeredApp);
  const source = upstream.source;
  const family = app || (source && !['api', 'registered', 'aliases', 'auto'].includes(source) ? source : '');
  if (family) return {key: `family:${family}`, name: family === 'v-lens' ? 'V-Lens OCR' : sourceLabel(family)};
}

export function catalogNodeName(model, upstream, context, placement) {
  const {nodes, primary, byEndpoint, byUpstream} = context;
  const runtime = byUpstream.get(upstream.id);
  const deployment = byEndpoint.get(endpointRoot(upstream.base_url));
  const remoteOllama = upstream.source === 'ollama-node' && upstream.id.match(/^ollama-node-(.+)-(?:qa|embedding|rerank)$/)?.[1];
  const lensTarget = upstream.name === 'v-lens-managed-ocr' && model.id?.split('--')[1];
  const nodeId = placement?.node_id || model.execution_placement?.node_id || remoteOllama || lensTarget || deployment?.target_id;
  if (!nodeId && runtime?.node_ids?.length) {
    return [...new Set(runtime.node_ids.map(id => nodes.get(id)?.name).filter(Boolean))].join(' · ');
  }
  if (nodeId) {
    if (nodeId === 'primary' || nodeId === '@primary' || nodeId === primary?.id) return primary?.name || '主节点';
    return nodes.get(nodeId)?.name || placement?.node_name || '';
  }
  const endpoint = endpointRoot(upstream.base_url);
  if (endpoint && upstream.kind === 'local') {
    try {
      const host = new URL(endpoint).hostname;
      const matches = [...new Set(nodes.values())].filter(node => [node.host, node.hostname, node.address].includes(host));
      if (matches.length === 1 && matches[0].name) return matches[0].name;
    } catch { /* Upstream address can be absent. */ }
  }
  if (['v-scheduler', 'model-hub', 'image-studio', 'v-voice', 'v-music', 'v-sub', 'video-structure', 'ml-server'].includes(upstream.source) ||
      (upstream.name === 'v-lens-ocr' && /^https?:\/\/v-lens(?=[:/]|$)/.test(upstream.base_url || ''))) {
    return primary?.name || '主节点';
  }
  return '';
}

export function groupCatalog(upstreams, models, mode = 'upstream', query = '', translate = label=>label, context = catalogNodes()) {
  const entries = new Map(upstreams.map(u => [u.id, {...u, catalogModels: []}]));
  for (const m of models) {
    const auto = m.virtual === true && m.upstream_source === 'auto';
    const id = auto ? 'virtual:auto' : m.upstream_id || 'catalog-aliases';
    if (!entries.has(id)) entries.set(id, {id, name: m.upstream_name || '快捷模型',
      source: m.upstream_source || 'aliases', base_url: m.upstream_url || '', manageable: false, virtual: auto, catalogModels: []});
    entries.get(id).catalogModels.push(m);
  }
  const needle = query.trim().toLocaleLowerCase();
  const groups = new Map();
  for (const u of entries.values()) {
    const shared = sharedCatalogGroup(u, context);
    const matchesSource = [u.name, translate(u.name || u.id), u.base_url, u.id, sourceLabel(u.source),
      translate(sourceLabel(u.source)), shared?.name].join(' ').toLocaleLowerCase().includes(needle);
    const rows = !needle || matchesSource ? u.catalogModels : u.catalogModels.filter(m =>
      [m.id, m.qualified, m.kind, translate(catalogNodeName(m, u, context)), ...(m.capabilities || []).flatMap(c=>[c,capabilityLabels[c]||'',translate(capabilityLabels[c]||c)])].join(' ').toLocaleLowerCase().includes(needle));
    if (needle && !matchesSource && !rows.length) continue;
    const key = shared?.key || (mode === 'application' ? (u.source === 'registered' && u.app_id ? u.app_id : u.source || 'other') : u.id);
    if (!groups.has(key)) groups.set(key, {key: mode + ':' + key,
      name: shared?.name || (mode === 'application' ? sourceLabel(key) : u.name || u.id), upstreams: [], count: 0});
    const group = groups.get(key);
    group.upstreams.push({...u, catalogModels: rows});
    group.count += rows.length;
  }
  return [...groups.values()];
}
