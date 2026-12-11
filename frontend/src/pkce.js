import {browserOperation,loadBrowserRust} from './gateway/playground-stream.js';

export async function sha256Base64url(verifier) {
 const operation=browserOperation(await loadBrowserRust(),'pkce_challenge');
 return operation(verifier);
}
