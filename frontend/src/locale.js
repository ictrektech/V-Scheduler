import { browserOperation } from './gateway/playground-stream.js';
let resolve;
export let localeOptions = {};
export function useBrowserLocale(instance) {
    const operation = browserOperation(instance, 'browser_locale');
    resolve = input => operation(JSON.stringify(input));
    localeOptions = Object.fromEntries(resolve({ operation: 'options' }));
}
function localeOperation(input) {
    if (!resolve)
        throw new Error('Browser locale runtime is not initialized');
    return resolve(input);
}
const parseLocale = (value) => localeOperation({ operation: 'normalize', value });
export const normalize = (value) => parseLocale(value) ?? 'en';
const key = 'v-scheduler:locale';
const vosKey = (name) => name === 'preferences-locale' ||
    ['VIVIBIT-', 'vben-web-antd-'].some(prefix => name?.startsWith(prefix) && name.endsWith('-preferences-locale'));
export function createLocaleController(env, changed) {
    const { window: w, document: d, navigator: n, storage: s } = env;
    const read = () => { try {
        return s.getItem(key);
    }
    catch {
        return null;
    } };
    const saved = read();
    let preference = localeOperation({ operation: 'preference', value: saved });
    let platform = null;
    let locale = 'en';
    let timer;
    let unsubscribe;
    let revision = 0;
    let disposed = false;
    function legacy() {
        if (w.parent === w)
            return [];
        try {
            return Array.from({ length: s.length }, (_, i) => s.key(i))
                .filter((name) => Boolean(name && vosKey(name)))
                .sort((a, b) => b.localeCompare(a, undefined, { numeric: true }))
                .map(name => s.getItem(name));
        }
        catch {
            return [];
        }
    }
    function apply() {
        const result = localeOperation({ preferred: preference, platform, legacy: platform ? [] : legacy(), browser: [...(n.languages ?? []), n.language] });
        locale = result.locale;
        d.documentElement.lang = locale;
        changed(locale, preference);
    }
    function setPreference(value, persist = true) {
        preference = localeOperation({ operation: 'preference', value });
        if (persist) {
            try {
                s.setItem(key, preference);
            }
            catch { }
        }
        apply();
    }
    function accept(value) {
        const next = parseLocale(value);
        if (!next || disposed)
            return false;
        platform = next;
        if (preference === 'auto')
            apply();
        return true;
    }
    async function connect(bridge) {
        const before = revision;
        unsubscribe = bridge.broadcast?.on?.('locale-change', (payload) => {
            if (accept(payload?.locale))
                revision++;
        });
        try {
            const snapshot = await bridge.getState?.();
            if (before === revision)
                accept(snapshot?.locale);
        }
        catch { }
    }
    const storage = (event) => {
        if (event.key === key || event.key === null)
            setPreference(read(), false);
        else if (vosKey(event.key) && preference === 'auto')
            apply();
    };
    const focus = () => { if (preference === 'auto')
        apply(); };
    const language = () => { if (preference === 'auto' && !platform)
        apply(); };
    w.addEventListener('storage', storage);
    w.addEventListener('focus', focus);
    w.addEventListener('languagechange', language);
    apply();
    if (w.vos_platform)
        void connect(w.vos_platform);
    else if (w.parent !== w) {
        const start = Date.now();
        timer = setInterval(() => {
            if (w.vos_platform) {
                clearInterval(timer);
                void connect(w.vos_platform);
            }
            else if (Date.now() - start >= 10000)
                clearInterval(timer);
        }, 50);
    }
    return {
        setPreference,
        get preference() { return preference; },
        get locale() { return locale; },
        dispose() {
            disposed = true;
            if (timer)
                clearInterval(timer);
            if (typeof unsubscribe === 'function')
                unsubscribe();
            w.removeEventListener('storage', storage);
            w.removeEventListener('focus', focus);
            w.removeEventListener('languagechange', language);
        },
    };
}
