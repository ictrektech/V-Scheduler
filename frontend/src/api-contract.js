import {browserOperation, loadBrowserRust} from './gateway/playground-stream.js';

export function apiContractRenderer(instance) {
  const render = browserOperation(instance, 'api_contract');
  return {
    resolveSchema: (spec, schema) => render(JSON.stringify({mode:'resolve', spec, schema})),
    schemaRows: (spec, schema) => render(JSON.stringify({mode:'rows', spec, schema})),
    operation: (spec, operation, language = 'en') => render(JSON.stringify({spec, operation, language})),
    paths: (spec, language = 'en') => render(JSON.stringify({mode:'paths', spec, language})),
  };
}

export async function loadApiContractRenderer() {
  return apiContractRenderer(await loadBrowserRust());
}
