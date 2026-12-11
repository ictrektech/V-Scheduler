export function browserOperation(instance: WebAssembly.Instance, name: string): (value: string) => unknown
export function loadBrowserRust(): Promise<WebAssembly.Instance>
export function streamParser(instance: WebAssembly.Instance): (endpoint: string, payload: string) => {text: string; reasoning: string}
export function loadPlaygroundStreamParser(): Promise<ReturnType<typeof streamParser>>
