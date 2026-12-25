export { vosAccessPrefix } from "./vos-path.js";
import { vosAccessPrefix } from "./vos-path.js";
import { remoteVosOAuth } from './remote-vos-oauth.js';
import { recordDiagnostic, authDiagnosticCode } from './diagnostics.js';
import { sha256Base64url } from './pkce.js';
export { sha256Base64url } from './pkce.js';
export function getSchedulerRuntime() {
    return window.frameElement?.schedulerRuntime;
}
const CLIENT_ID = 'com.ictrek.v-scheduler';
const SCOPE = 'openid profile email';
const TOKEN_CACHE_KEY = 'v_scheduler_vos_token';
let tokenPromise = null;
let memoryToken = null;
// Limit authorization prompts and never reuse the credential rejected by the server.
let lastAuthorizeAt = 0;
let rejectedTokens = new Set();
let applicationToken = null;
let oauthPromise = null;
let lastRefreshAt = 0, authEpoch = 0;
let platformSubject = null, platformLoggedOut = false;
let identityCheck = null, opaqueStore = false;
const AUTHORIZE_MIN_INTERVAL_MS = 30_000;
const accessPrefix = vosAccessPrefix();
const remoteOAuth = accessPrefix
    ? remoteVosOAuth(accessPrefix, CLIENT_ID, async () => (await window.vos_platform?.getState?.())?.user)
    : null;
let remoteToken = null;
export const hasRemoteVosEntry = !!remoteOAuth;
export async function authorizeRemoteVos() {
    if (remoteOAuth)
        remoteToken = await remoteOAuth.authorize();
}
export async function getVOSBearerToken() {
    const runtime = getSchedulerRuntime();
    if (runtime)
        return runtime.token();
    if (!remoteOAuth && opaqueStore && platformLoggedOut && !identityCheck)
        checkPlatformIdentity();
    while (identityCheck)
        await identityCheck;
    if (platformLoggedOut && !remoteOAuth)
        return null;
    // A rotated host token must not wait behind a pending iframe grant.
    if (tokenPromise && !remoteOAuth && !platformLoggedOut && currentHostToken())
        return resolveVOSBearerToken();
    if (tokenPromise)
        return tokenPromise;
    const resolution = resolveVOSBearerToken();
    const epoch = authEpoch;
    const pending = resolution.then(async token => {
        while (identityCheck)
            await identityCheck;
        return epoch === authEpoch ? token : null;
    }).catch(error => { recordDiagnostic(authDiagnosticCode(error), "token_resolve"); return null; }).finally(() => {
        if (tokenPromise === pending)
            tokenPromise = null;
    });
    tokenPromise = pending;
    return pending;
}
export function isRuntimeAuthError(error) {
    if (!error || typeof error !== 'object')
        return false;
    const failure = error;
    return (failure.response?.status ?? failure.status) === 401;
}
export async function withRuntimeToken(send, read) {
    let rejected = false;
    let transientRetries = 0;
    for (;;) {
        const token = await getVOSBearerToken();
        try {
            if (!token)
                throw Object.assign(new Error('VOS authentication required'), { status: 401 });
            return await send(token);
        }
        catch (error) {
            const failure = error;
            const status = failure.response?.status || failure.status;
            if (token && status === 401) {
                clearCachedVOSBearerToken(token);
                if (read && !rejected) {
                    rejected = true;
                    continue;
                }
            }
            if (!read || (status !== 401 && status !== 408 && status !== 502 && status !== 503
                && status !== 504 && !(failure.code === 'ERR_NETWORK')) || transientRetries >= 2) {
                if (isRuntimeAuthError(error))
                    getSchedulerRuntime()?.authenticationRequired?.();
                throw error;
            }
            const delay = transientRetries++ === 0 ? 300 : 950;
            await new Promise(resolve => setTimeout(resolve, delay));
        }
    }
}
export function getCachedVOSBearerToken() {
    return identityCheck || platformLoggedOut ? null : readCachedToken();
}
export function clearCachedVOSBearerToken(failedToken) {
    const runtime = getSchedulerRuntime();
    if (failedToken && runtime?.rejectToken) {
        runtime.rejectToken(failedToken);
        return;
    }
    const rejected = failedToken || memoryToken?.access_token;
    if (rejected) {
        rejectedTokens.add(rejected);
        if (rejectedTokens.size > 16)
            rejectedTokens.delete(rejectedTokens.values().next().value);
    }
    if (!failedToken || memoryToken?.access_token === failedToken)
        memoryToken = null;
    if (!failedToken || remoteToken === failedToken) {
        remoteToken = null;
        remoteOAuth?.clearToken(failedToken);
    }
    try {
        sessionStorage.removeItem(TOKEN_CACHE_KEY);
        localStorage.removeItem(TOKEN_CACHE_KEY);
    }
    catch {
        // Best-effort cache cleanup.
    }
}
async function resolveVOSBearerToken() {
    if (remoteOAuth) {
        if (!window.vos_platform?.getState)
            await waitForOAuth2();
        remoteToken = await remoteOAuth.readToken();
        if (usableToken(remoteToken))
            return remoteToken;
    }
    const host = currentHostToken();
    if (host) {
        const subject = tokenSubject(host);
        if (platformSubject && subject && platformSubject !== subject)
            resetPlatformSession(subject);
        if (subject)
            platformSubject = subject;
        rememberToken({ access_token: host, expires_in: 3600 });
        if (window.parent && window.parent !== window)
            void requestApplicationToken();
        return host;
    }
    const epoch = authEpoch;
    if (applicationToken && usableToken(applicationToken.access_token) && Date.now() < applicationToken.expires_at) {
        memoryToken = { access_token: applicationToken.access_token, expires_at: applicationToken.expires_at };
        return applicationToken.access_token;
    }
    const cached = readCachedToken();
    if (cached)
        return cached;
    const fastpath = await requestApplicationToken();
    if (epoch !== authEpoch)
        return null;
    if (fastpath) {
        return fastpath.access_token;
    }
    {
        const injected = currentHostToken();
        if (injected) {
            rememberToken({ access_token: injected, expires_in: 3600 });
            recordDiagnostic('VOS_AUTH_REFRESHED', 'platform_rotation', 'info');
            return injected;
        }
    }
    return null;
}
function usableToken(token) {
    if (!token || rejectedTokens.has(token))
        return false;
    const expiry = tokenExpiry(token);
    return expiry === null || Date.now() + 30_000 < expiry;
}
function tokenExpiry(token) {
    try {
        const payload = JSON.parse(atob(token.split('.')[1].replace(/-/g, '+').replace(/_/g, '/')));
        return typeof payload.exp === 'number' ? payload.exp * 1000 : null;
    }
    catch {
        return null;
    }
}
function currentHostToken() {
    // Platform storage is refreshed in place; the iframe injection may be an old snapshot.
    const stored = tokenFromLocalStorage();
    if (usableToken(stored))
        return stored;
    const injected = tokenFromInjectedContext();
    return usableToken(injected) && (!platformSubject || tokenSubject(injected) === platformSubject) ? injected : null;
}
function readCachedToken() {
    return memoryToken && usableToken(memoryToken.access_token) && Date.now() < memoryToken.expires_at ? memoryToken.access_token : null;
}
function cacheToken(token) {
    const expires_at = Math.min(Date.now() + Math.max(1, Number(token.expires_in || 3600) - 60) * 1000, tokenExpiry(token.access_token) ?? Infinity);
    applicationToken = { ...token, refresh_token: token.refresh_token || applicationToken?.refresh_token, expires_at };
    rememberToken(token);
}
function tokenSubject(token) { try {
    const p = JSON.parse(atob(token.split('.')[1].replace(/-/g, '+').replace(/_/g, '/')));
    return typeof p.sub === 'string' ? p.sub : null;
}
catch {
    return null;
} }
function resetPlatformSession(subject) {
    authEpoch++;
    const injected = tokenFromInjectedContext();
    if (injected && (!subject || tokenSubject(injected) !== subject))
        clearCachedVOSBearerToken(injected);
    applicationToken = memoryToken = tokenPromise = oauthPromise = null;
    lastAuthorizeAt = lastRefreshAt = 0;
    platformSubject = subject;
    platformLoggedOut = !subject;
    recordDiagnostic('VOS_PLATFORM_SESSION_CHANGED', subject ? 'platform_identity' : 'platform_logout', 'info');
}
function checkPlatformIdentity() {
    const bridge = window.vos_platform;
    // Production VOS persists encrypted state. Only the bridge can tell us
    // whether a rewrite means rotation, logout or an account switch.
    const check = Promise.resolve().then(async () => {
        const user = bridge?.platform?.getUser
            ? await bridge.platform.getUser()
            : (await bridge?.getState?.())?.user;
        return user?.sub || null;
    });
    const pending = awaitVOS(check, 3000).catch(() => null).then(subject => {
        if (identityCheck !== pending)
            return;
        const previous = platformSubject || tokenSubject(applicationToken?.access_token) || tokenSubject(memoryToken?.access_token);
        if (!subject || (previous && subject !== previous))
            resetPlatformSession(subject);
        else {
            platformSubject = subject;
            platformLoggedOut = false;
        }
        identityCheck = null;
    });
    identityCheck = pending;
}
window.addEventListener?.('storage', (event) => {
    if (remoteOAuth || (event.key !== null && event.key !== 'core-access' && !event.key?.endsWith('-core-access')))
        return;
    identityCheck = null;
    opaqueStore = !!event.newValue && !tokenFromAccessStore(event.newValue);
    if (opaqueStore)
        checkPlatformIdentity();
    else if (!event.newValue)
        resetPlatformSession(null);
    else
        platformLoggedOut = false;
});
async function awaitVOS(operation, timeoutMs) {
    let timer;
    try {
        return await Promise.race([operation, new Promise((_, reject) => {
                timer = setTimeout(() => reject(new Error('VOS session request timed out')), timeoutMs);
            })]);
    }
    finally {
        clearTimeout(timer);
    }
}
async function requestApplicationToken() {
    if (oauthPromise)
        return oauthPromise;
    if (applicationToken && usableToken(applicationToken.access_token) && Date.now() < applicationToken.expires_at) {
        return applicationToken;
    }
    const epoch = authEpoch;
    const pending = (async () => {
        if (applicationToken?.refresh_token) {
            if (Date.now() - lastRefreshAt < 5000)
                return null;
            lastRefreshAt = Date.now();
            const oauth2 = await waitForOAuth2();
            if (oauth2) {
                try {
                    const refreshed = await awaitVOS(oauth2.token({ grant_type: 'refresh_token', refresh_token: applicationToken.refresh_token, client_id: CLIENT_ID }), 12_000);
                    if (epoch !== authEpoch)
                        return null;
                    if (!usableToken(refreshed?.access_token))
                        throw new Error('invalid_grant');
                    cacheToken(refreshed);
                    recordDiagnostic('VOS_AUTH_REFRESHED', 'oauth_refresh', 'info');
                    return refreshed;
                }
                catch (error) {
                    recordDiagnostic(authDiagnosticCode(error), 'oauth_refresh');
                    if (epoch !== authEpoch)
                        return null;
                    if (authDiagnosticCode(error) === 'VOS_JWT_EXPIRED' || /HTTP (?:400|401)\b|invalid_grant|unsupported_grant_type|invalid_client|revoked|refresh.*expired/i.test(String(error?.message || error)))
                        applicationToken = null;
                    else
                        return null;
                }
            }
        }
        try {
            const token = await requestFastpathToken();
            if (epoch !== authEpoch || !token?.access_token || !usableToken(token.access_token))
                return null;
            cacheToken(token);
            recordDiagnostic("VOS_AUTH_REFRESHED", "oauth_authorize", "info");
            return token;
        }
        catch (error) {
            recordDiagnostic(authDiagnosticCode(error), 'oauth_authorize');
            // Let the platform rotate its token in place; all callers share this wait.
            if (authDiagnosticCode(error) === 'VOS_JWT_EXPIRED') {
                const start = performance.now();
                while (performance.now() - start < 2500) {
                    if (currentHostToken())
                        break;
                    await new Promise(resolve => setTimeout(resolve, 50));
                }
            }
            return null;
        }
    })().catch(error => { recordDiagnostic(authDiagnosticCode(error), 'oauth_recovery'); return null; }).finally(() => { if (oauthPromise === pending) oauthPromise = null; });
    oauthPromise = pending;
    return oauthPromise;
}
function rememberToken(token) {
    const ttl = Math.max(1, Number(token.expires_in || 3600) - 60);
    memoryToken = { access_token: token.access_token, expires_at: Math.min(Date.now() + ttl * 1000, tokenExpiry(token.access_token) ?? Infinity) };
}
async function requestFastpathToken() {
    // 限频：授权流程会弹出"授权确认"窗口，token 失效风暴时不反复打扰用户，
    // 冷却期内保留页面并稍后重试，技术原因仅进入诊断日志。
    if (Date.now() - lastAuthorizeAt < AUTHORIZE_MIN_INTERVAL_MS)
        return null;
    const oauth2 = await waitForOAuth2();
    if (!oauth2)
        return null;
    lastAuthorizeAt = Date.now();
    const verifier = randomBase64url();
    const state = randomBase64url();
    const nonce = randomBase64url();
    const codeChallenge = await sha256Base64url(verifier);
    // VOS owns the lifetime of the consent dialog. A slow human response must
    // not be discarded or leave a second authorization queued behind it.
    const auth = await oauth2.authorize({
        client_id: CLIENT_ID,
        response_type: 'code',
        scope: SCOPE,
        state,
        code_challenge: codeChallenge,
        code_challenge_method: 'S256',
        nonce,
    });
    if (auth.state !== state)
        throw new Error('VOS OIDC state mismatch');
    const token = await awaitVOS(oauth2.token({
        grant_type: 'authorization_code',
        code: auth.code,
        code_verifier: verifier,
        client_id: CLIENT_ID,
    }), 12_000);
    return token?.access_token ? token : null;
}
async function waitForOAuth2(timeoutMs = 3000) {
    const existing = window.vos_platform?.api?.v1000?.oauth2;
    if (isOAuth2(existing))
        return existing;
    const start = Date.now();
    return new Promise(resolve => {
        const timer = window.setInterval(() => {
            const oauth2 = window.vos_platform?.api?.v1000?.oauth2;
            if (isOAuth2(oauth2)) {
                window.clearInterval(timer);
                resolve(oauth2);
            }
            else if (Date.now() - start >= timeoutMs) {
                window.clearInterval(timer);
                resolve(null);
            }
        }, 50);
    });
}
function isOAuth2(value) {
    return typeof value?.authorize === 'function' && typeof value?.token === 'function';
}
function tokenFromInjectedContext() {
    const token = window.__VOS_APP_CONTEXT__?.accessToken ||
        window.__VOS_APP_CONTEXT__?.token ||
        window.__VOS_ACCESS_TOKEN__;
    return typeof token === 'string' && token.trim() ? token.trim() : null;
}
function tokenFromLocalStorage() {
    try {
        const directKeys = ['core-access', 'VIVIBIT-core-access'];
        for (const key of directKeys) {
            const token = tokenFromAccessStore(localStorage.getItem(key));
            if (usableToken(token))
                return token;
        }
        for (let i = 0; i < localStorage.length; i += 1) {
            const key = localStorage.key(i);
            if (!key || !key.endsWith('-core-access'))
                continue;
            const token = tokenFromAccessStore(localStorage.getItem(key));
            if (usableToken(token))
                return token;
        }
    }
    catch {
        return null;
    }
    return null;
}
function tokenFromAccessStore(raw) {
    if (!raw)
        return null;
    try {
        const data = JSON.parse(raw);
        const token = data?.accessToken || data?.access_token || data?.token;
        return typeof token === 'string' && token.trim() ? token.trim() : null;
    }
    catch {
        return null;
    }
}
function randomBase64url(byteLength = 32) {
    const bytes = new Uint8Array(byteLength);
    crypto.getRandomValues(bytes);
    return base64url(bytes);
}
function base64url(bytes) {
    let raw = '';
    for (let i = 0; i < bytes.length; i += 1) {
        raw += String.fromCharCode(bytes[i]);
    }
    return btoa(raw).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}
