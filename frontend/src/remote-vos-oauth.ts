// Application-scoped OAuth for remote VOS relays whose iframe bridge uses root URLs.
type VosUser = {sub: string; session_expires_at?: number};
type Session = {access_token: string; expires: number; sub: string};
type Credentials = {access_token: string; expires_in?: number};

export function remoteVosOAuth(prefix: string, clientId: string, getUser: () => Promise<VosUser | null | undefined>) {
  const key = `vos-app-token:${prefix}:${clientId}`;
  let current: Session | null = null;
  const readToken = async () => {
    const user = await getUser();
    // A newly mounted work area can start before VOS has injected its bridge.
    if (user === undefined) return null;
    if (!current) {
      try { current = JSON.parse(sessionStorage.getItem(key) ?? 'null'); }
      catch { /* Storage can be unavailable. */ }
    }
    if (user && current?.sub === user.sub && current.expires > Date.now()) return current.access_token;
    clearToken();
    return null;
  };
  function clearToken() {
    current = null;
    try { sessionStorage.removeItem(key); } catch { /* Storage can be unavailable. */ }
  }

  let pending: Promise<string> | undefined;
  function authorize() {
    if (pending) return pending;
    // Open during the user gesture. The popup remains same-origin throughout.
    const popup = window.open('about:blank', '_blank', 'popup,width=540,height=700');
    if (!popup) return Promise.reject(new Error('VOS sign-in popup was blocked'));
    pending = complete(popup).finally(() => { popup.close(); pending = undefined; });
    return pending;
  }

  async function complete(popup: Window) {
    const user = await getUser();
    if (!user?.sub) throw new Error('VOS sign-in required');
    const callback = new URL(`${prefix}/app/${clientId}/oauth-callback.html`, location.origin);
    const login = new URL(`${prefix}/`, location.origin);
    if (login.origin !== location.origin || callback.origin !== location.origin) throw new Error('Invalid VOS access path');
    const verifier = random(), state = random();
    const challenge = base64url(new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier))));
    const params = new URLSearchParams({
      response_type: 'code', client_id: clientId, redirect_uri: callback.href,
      scope: 'openid profile email', state, nonce: random(),
      code_challenge: challenge, code_challenge_method: 'S256',
    });
    login.hash = '/oauth2/authorize?' + params;
    popup.location.replace(login.href);
    const code = await waitForCode(popup, callback, state);
    const response = await fetch(`${prefix}/v1000/oauth2/token`, {
      method: 'POST', redirect: 'error',
      body: new URLSearchParams({
        grant_type: 'authorization_code', client_id: clientId,
        redirect_uri: callback.href, code_verifier: verifier, code,
      }),
    });
    if (!response.ok) throw new Error(`VOS token request failed: HTTP ${response.status}`);
    const credentials: Credentials = await response.json();
    if (tokenSubject(credentials.access_token) !== user.sub || (await getUser())?.sub !== user.sub) {
      throw new Error('VOS session changed');
    }
    current = {
      access_token: credentials.access_token, sub: user.sub,
      expires: Math.min(Date.now() + Math.max(0, Number(credentials.expires_in ?? 300) - 30) * 1000,
        user.session_expires_at || Infinity),
    };
    try { sessionStorage.setItem(key, JSON.stringify(current)); } catch { /* Current page can still sign in. */ }
    return current.access_token;
  }

  return {readToken, clearToken, authorize};
}

async function waitForCode(popup: Window, callback: URL, state: string) {
  const deadline = Date.now() + 120_000;
  while (!popup.closed && Date.now() < deadline) {
    let current: URL | undefined;
    try { current = new URL(popup.location.href); } catch { /* Wait until same-origin. */ }
    if (current?.origin === callback.origin && current.pathname === callback.pathname) {
      const code = current.searchParams.get('code');
      if (!code || current.searchParams.get('state') !== state) throw new Error('Invalid VOS OAuth callback');
      popup.history.replaceState(null, '', callback.href);
      return code;
    }
    await new Promise(resolve => setTimeout(resolve, 150));
  }
  throw new Error('VOS sign-in was closed or timed out');
}

function tokenSubject(token: string) {
  try {
    const payload = token.split('.')[1].replace(/-/g, '+').replace(/_/g, '/');
    return JSON.parse(atob(payload)).sub;
  } catch {
    return null;
  }
}

function random() {
  return base64url(crypto.getRandomValues(new Uint8Array(32)));
}

function base64url(bytes: Uint8Array) {
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}
