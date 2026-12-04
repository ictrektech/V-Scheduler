// The relay's device prefix appears in browser URLs and is stripped before VOS routing.
export function vosAccessPrefix(pathname = globalThis.location?.pathname ?? '') {
 const route = /\/(?:app|api)\/com\.ictrek\.[\w.-]+(?=\/|$)/.exec(pathname);
 return route ? pathname.slice(0, route.index) : '';
}
