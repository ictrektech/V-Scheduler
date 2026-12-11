import {browserOperation} from './playground-stream.js';

// Retain the latest test for each model and upstream in browser storage.
const LIMIT = 200;
let execute;
export let resultLabels;
export let reachabilityLabels;

export function useModelTests(instance) {
  const operation = browserOperation(instance,'model_test');
  execute = input => operation(JSON.stringify(input));
  const labels = execute({operation:'labels'});
  resultLabels = labels.result;
  reachabilityLabels = labels.reachability;
}
let cachedScope;
let cachedResults;
const key = (upstream, model) => JSON.stringify([upstream, model]);
export function modelTestScope(apiBase, auth) {
  return execute({operation:'scope',api:apiBase,method:auth?.auth_method,identity:auth?.identity})??undefined;
}
function resultsFor(scope) {
  if (scope === cachedScope && cachedResults) return cachedResults;
  let entries = [];
  try {
    const stored = JSON.parse(window.localStorage.getItem(scope) || '[]');
    if (Array.isArray(stored)) entries = stored.slice(-LIMIT).filter(entry =>
      Array.isArray(entry) && typeof entry[0] === 'string' && entry[1] &&
      Object.hasOwn(resultLabels, entry[1].outcome) && Object.hasOwn(reachabilityLabels, entry[1].reachability) &&
      typeof entry[1].at === 'string' && Number.isFinite(Date.parse(entry[1].at)));
  } catch {
    // Browser policy, quota or malformed storage can leave this session in memory only.
  }
  cachedScope = scope;
  cachedResults = new Map(entries);
  return cachedResults;
}
export function lastModelTest(scope, upstream, model) {
  return scope ? resultsFor(scope).get(key(upstream, model)) : undefined;
}
export function rememberModelTest(scope, upstream, model, result, address) {
  if (!scope || !upstream || upstream === 'auto' || !model ||
      !Object.hasOwn(resultLabels, result.outcome) || !Object.hasOwn(reachabilityLabels, result.reachability)) return;
  const results = resultsFor(scope);
  const id = key(upstream, model);
  results.delete(id);
  results.set(id, { outcome: result.outcome, reachability: result.reachability,
    host: upstreamHost(address), at: new Date().toISOString() });
  if (results.size > LIMIT) results.delete(results.keys().next().value);
  try { window.localStorage.setItem(scope, JSON.stringify([...results])); } catch { /* Keep the current page usable. */ }
  window.dispatchEvent(new Event('vscheduler:model-test'));
}

export function executionLocation(upstream, vosHost) {
  return execute({operation:'location',upstream,vos:vosHost,host:upstreamHost(upstream?.base_url)});
}

export function classifyModelTest(status, payload, upstreamResponded) {
  const raw = payload?.error;
  return execute({operation:'classify',status,responded:Boolean(upstreamResponded),
    code:String(raw?.code||payload?.code||''),
    message:String(raw?.message||(typeof raw==='string'?raw:'')),
  });
}

export function upstreamHost(address) {
  try {
    const url = new URL(address);
    return ['http:', 'https:'].includes(url.protocol) ? url.host : '';
  } catch { return ''; }
}
