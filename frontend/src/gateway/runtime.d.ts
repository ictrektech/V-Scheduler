export function mountGateway(root: ShadowRoot, options: {
  apiBase: string; token: () => Promise<string | null>; clearToken: (rejected?: string) => void;
  browserRust: WebAssembly.Instance;
  locale: () => string; visible: () => boolean; administrator: () => boolean;
  select: (tab: string) => void;
  manageKey?: (upstreamId: string, model: string) => void;
  unavailableServices?: () => Promise<{id:string;name:string}[]>;
  configuredNodes?: () => {id:string;primary?:boolean;display_name?:string;vos_node?:{display_name?:string}}[];
  openService?: (id:string) => void;
}): { started: Promise<void>; select: (tab: string) => void; updateLocale: () => void; updatePrivileges: () => void; dispose: () => void }
