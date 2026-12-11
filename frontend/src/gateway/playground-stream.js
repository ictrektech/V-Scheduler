export function browserOperation({exports: {prepare, memory, ...operations}}, name) {
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  const operation = operations[name];
  return value => {
    const input = encoder.encode(value);
    const offset = prepare(input.length);
    new Uint8Array(memory.buffer, offset, input.length).set(input);
    const packed = BigInt.asUintN(64, operation());
    const output = Number(packed >> 32n);
    const length = Number(packed & 0xffffffffn);
    return JSON.parse(decoder.decode(new Uint8Array(memory.buffer, output, length)));
  };
}

export function streamParser(instance) {
  const normalize = browserOperation(instance, 'normalize');
  return (endpoint, payload) => {
    const result = normalize(endpoint + "\n" + payload);
    if ('message' in result) {
      const error = new Error(result.message);
      error.code = result.code ?? undefined;
      throw error;
    }
    if (result.invalid) throw Object.assign(new Error('Invalid inference stream event'), {code:'INVALID_STREAM_EVENT'});
    return result;
  };
}

let loading;
export function loadBrowserRust() {
  loading ??= (async () => {
    const response = await fetch(new URL('./playground-stream.wasm', import.meta.url));
    if (!response.ok) throw new Error('Unable to load the inference stream parser');
    const { instance } = await WebAssembly.instantiate(await response.arrayBuffer());
    return instance;
  })().catch(error => {
    loading = undefined;
    throw error;
  });
  return loading;
}

export async function loadPlaygroundStreamParser() {
  return streamParser(await loadBrowserRust());
}
