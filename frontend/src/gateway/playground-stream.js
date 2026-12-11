export function streamParser({ exports: { prepare, memory, normalize } }) {
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  return (endpoint, payload) => {
    const input = encoder.encode(endpoint + "\n" + payload);
    const offset = prepare(input.length);
    new Uint8Array(memory.buffer, offset, input.length).set(input);
    const packed = BigInt.asUintN(64, normalize());
    const output = Number(packed >> 32n);
    const length = Number(packed & 0xffffffffn);
    const result = JSON.parse(decoder.decode(new Uint8Array(memory.buffer, output, length)));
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
export function loadPlaygroundStreamParser() {
  loading ??= (async () => {
    const response = await fetch(new URL('./playground-stream.wasm', import.meta.url));
    if (!response.ok) throw new Error('Unable to load the inference stream parser');
    const { instance } = await WebAssembly.instantiate(await response.arrayBuffer());
    return streamParser(instance);
  })().catch(error => {
    loading = undefined;
    throw error;
  });
  return loading;
}
