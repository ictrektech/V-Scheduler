import { sha256Base64url } from './pkce.js';
export function remoteVosOAuth(prefix, clientId, getUser) {
    const key = `vos-app-token:${prefix}:${clientId}`;
    const endpoint = `${prefix}/api/${clientId}/api/v1/browser-session`;
    let current = null;
    let rejected;
    let restoring;
    const readToken = async () => {
        const user = await getUser();
        // A newly mounted work area can start before VOS has injected its bridge.
        if (user === undefined)
            return null;
        if (!current) {
            try {
                current = JSON.parse(sessionStorage.getItem(key) ?? 'null');
            }
            catch { /* Storage can be unavailable. */ }
        }
        if (user && current?.sub === user.sub && current.expires > Date.now() && current.access_token !== rejected)
            return current.access_token;
        if (current && user?.sub !== current.sub)
            clearToken();
        current = null;
        if (!user?.sub) {
            clearToken();
            return null;
        }
        if (!restoring) {
            restoring = requestSession(user.sub, { rejected_access_token: rejected })
                .catch(() => null).finally(() => { restoring = undefined; });
        }
        return restoring;
    };
    function clearToken(failedToken) {
        current = null;
        rejected = failedToken;
        try {
            sessionStorage.removeItem(key);
        }
        catch { /* Storage can be unavailable. */ }
    }
    let pending;
    function authorize() {
        if (pending)
            return pending;
        // Open during the user gesture. The popup remains same-origin throughout.
        const popup = window.open('about:blank', '_blank');
        if (!popup)
            return Promise.reject(new Error('VOS sign-in popup was blocked'));
        pending = complete(popup).finally(() => { popup.close(); pending = undefined; });
        return pending;
    }
    async function complete(popup) {
        const user = await getUser();
        if (!user?.sub)
            throw new Error('VOS sign-in required');
        const callback = new URL(`${prefix}/app/${clientId}/oauth-callback.html`, location.origin);
        const login = new URL(`${prefix}/`, location.origin);
        if (login.origin !== location.origin || callback.origin !== location.origin)
            throw new Error('Invalid VOS access path');
        const verifier = random(), state = random();
        const challenge = await sha256Base64url(verifier);
        const params = new URLSearchParams({
            response_type: 'code', client_id: clientId, redirect_uri: callback.href,
            scope: 'openid profile email', state, nonce: random(),
            code_challenge: challenge, code_challenge_method: 'S256',
        });
        login.hash = '/oauth2/authorize?' + params;
        popup.location.replace(login.href);
        const code = await waitForCode(popup, callback, state);
        return requestSession(user.sub, { code, code_verifier: verifier });
    }
    async function requestSession(subject, fields) {
        const response = await fetch(endpoint, {
            method: 'POST', redirect: 'error', credentials: 'same-origin', cache: 'no-store',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ prefix, subject, ...fields }),
        });
        if (!response.ok)
            throw new Error(`VOS session request failed: HTTP ${response.status}`);
        const credentials = await response.json();
        if (tokenSubject(credentials.access_token) !== subject || (await getUser())?.sub !== subject) {
            throw new Error('VOS session changed');
        }
        current = {
            access_token: credentials.access_token, sub: subject,
            expires: Date.now() + Math.max(0, Number(credentials.expires_in ?? 0)) * 1000,
        };
        rejected = undefined;
        try {
            sessionStorage.setItem(key, JSON.stringify(current));
        }
        catch { /* Current page can still sign in. */ }
        return current.access_token;
    }
    return { readToken, clearToken, authorize };
}
async function waitForCode(popup, callback, state) {
    const deadline = Date.now() + 120_000;
    while (!popup.closed && Date.now() < deadline) {
        let current;
        try {
            current = new URL(popup.location.href);
        }
        catch { /* Wait until same-origin. */ }
        if (current?.origin === callback.origin && current.pathname === callback.pathname) {
            const code = current.searchParams.get('code');
            if (!code || current.searchParams.get('state') !== state)
                throw new Error('Invalid VOS OAuth callback');
            popup.history.replaceState(null, '', callback.href);
            return code;
        }
        await new Promise(resolve => setTimeout(resolve, 150));
    }
    throw new Error('VOS sign-in was closed or timed out');
}
function tokenSubject(token) {
    try {
        const payload = token.split('.')[1].replace(/-/g, '+').replace(/_/g, '/');
        return JSON.parse(atob(payload)).sub;
    }
    catch {
        return null;
    }
}
function random() {
    return base64url(crypto.getRandomValues(new Uint8Array(32)));
}
function base64url(bytes) {
    return btoa(String.fromCharCode(...bytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}
