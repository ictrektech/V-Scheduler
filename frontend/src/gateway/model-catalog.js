import {CAPABILITIES} from './model-options.js';
import {browserOperation} from './playground-stream.js';

const capabilities = Object.fromEntries(CAPABILITIES);

export function catalogNodes(inventory = {}, deployments = [], configured = [], runtime = []) {
  return {
    inventory, deployments, runtime,
    configured: configured.map(node => ({...node,name:node.display_name||node.vos_node?.display_name})),
  };
}

function hosts(upstreams) {
  const entries = new Map();
  for (const upstream of upstreams) {
    const endpoint = (upstream.base_url || '').replace(/\/+$/, '').replace(/\/v1$/, '');
    try { entries.set(endpoint, new URL(endpoint).hostname); } catch { /* Missing endpoint. */ }
  }
  return Object.fromEntries(entries);
}

export function modelCatalog(instance) {
  const run = browserOperation(instance, 'model_catalog');
  const read = payload => run(JSON.stringify(payload));
  const sourceLabels = read({kind:'labels'});
  const sourceLabel = source => Object.hasOwn(sourceLabels, source)
    ? sourceLabels[source] : source || '其他来源';
  return {
    sourceLabel,
    groupCatalog(upstreams, models, mode = 'upstream', query = '', translate = label=>label, context = catalogNodes()) {
      const labels = {};
      if (query.trim()) {
        const names = [
          ...Object.values(sourceLabels), ...Object.values(capabilities), '本机主节点', '分节点',
          ...upstreams.flatMap(upstream => [upstream.name||upstream.id,sourceLabel(upstream.source)]),
          ...models.map(model => model.upstream_name||'快捷模型'),
          ...[...(context.inventory.items||[]),...(context.inventory.cluster_nodes||[]),...context.configured]
            .map(node => node.name),
        ];
        for (const label of new Set(names.filter(Boolean))) {
          const translated=translate(label);
          if (translated!==label) Object.defineProperty(labels,label,{value:translated,enumerable:true});
        }
      }
      const groups = read({
        upstreams,models,mode,query,labels,capabilities,context,
        hosts:hosts([...upstreams,...models.filter(model => model.upstream_url).map(model => ({base_url:model.upstream_url}))]),
      });
      for (const group of groups) {
        for (const upstream of group.upstreams) {
          upstream.catalogModels = upstream.catalogModels.map(index=>models[index]);
        }
      }
      return groups;
    },
    catalogNodeNames(placements, context = catalogNodes(), translate = label=>label) {
      const labels = Object.fromEntries(['本机主节点','分节点'].map(label=>[label,translate(label)]));
      return read({kind:'nodes',labels,placements,context,hosts:hosts(placements.map(row=>row.upstream))});
    },
  };
}
