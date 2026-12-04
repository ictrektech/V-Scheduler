export const localeOptions = {
 'zh-CN': '简体中文',
 'zh-TW': '繁體中文',
 en: 'English',
 ja: '日本語',
 ko: '한국어',
 ru: 'Русский',
 fr: 'Français',
} as const
export type Locale = keyof typeof localeOptions
export type Preference = Locale | 'auto'
const isLocale = (value: unknown): value is Locale =>
 typeof value === 'string' && Object.hasOwn(localeOptions, value)

function parseLocale(value: unknown): Locale | null {
 if (typeof value !== 'string') return null
 const tag = value.trim().replaceAll('_', '-').toLowerCase()
 const [language] = tag.split('-')
 if (language === 'zh') {
  return /-(tw|hk|mo|hant)(-|$)/.test(tag) ? 'zh-TW' : 'zh-CN'
 }
 return isLocale(language) ? language : null
}
export const normalize = (value: unknown): Locale => parseLocale(value) ?? 'en'

const key = 'v-scheduler:locale'
const vosKey = (name: string | null) => name === 'preferences-locale' ||
 ['VIVIBIT-', 'vben-web-antd-'].some(prefix => name?.startsWith(prefix) && name.endsWith('-preferences-locale'))

export function createLocaleController(
 env: { window: any; document: Document; navigator: Navigator; storage: Storage },
 changed: (value: Locale, preference: Preference) => void,
) {
 const { window: w, document: d, navigator: n, storage: s } = env
 const read = () => { try { return s.getItem(key) } catch { return null } }
 const saved = read()
 let preference: Preference = isLocale(saved) ? saved : 'auto'
 let platform: Locale | null = null
 let locale: Locale = 'en'
 let timer: ReturnType<typeof setInterval> | undefined
 let unsubscribe: (() => void) | undefined
 let revision = 0
 let disposed = false

 function legacy() {
  if (w.parent === w) return null
  try {
   const keys = Array.from({ length: s.length }, (_, i) => s.key(i))
    .filter((name): name is string => Boolean(name && vosKey(name)))
    .sort((a, b) => b.localeCompare(a, undefined, { numeric: true }))
   for (const name of keys) {
    const raw = s.getItem(name)
    let value: unknown = raw
    try {
     const parsed = JSON.parse(raw ?? 'null')
     value = parsed?.value ?? parsed
    } catch {}
    const stored = parseLocale(value)
    if (stored) return stored
   }
  } catch {}
  return null
 }

 function apply() {
  const browser = () => [...(n.languages ?? []), n.language].map(parseLocale).find(Boolean) ?? 'en'
  locale = preference === 'auto' ? platform ?? legacy() ?? browser() : preference
  d.documentElement.lang = locale
  changed(locale, preference)
 }

 function setPreference(value: string | null, persist = true) {
  preference = isLocale(value) ? value : 'auto'
  if (persist) { try { s.setItem(key, preference) } catch {} }
  apply()
 }

 function accept(value: unknown) {
  const next = parseLocale(value)
  if (!next || disposed) return false
  platform = next
  if (preference === 'auto') apply()
  return true
 }

 async function connect(bridge: any) {
  const before = revision
  unsubscribe = bridge.broadcast?.on?.('locale-change', (payload: { locale?: string }) => {
   if (accept(payload?.locale)) revision++
  })
  try {
   const snapshot = await bridge.getState?.()
   if (before === revision) accept(snapshot?.locale)
  } catch {}
 }

 const storage = (event: StorageEvent) => {
  if (event.key === key || event.key === null) setPreference(read(), false)
  else if (vosKey(event.key) && preference === 'auto') apply()
 }
 const focus = () => { if (preference === 'auto') apply() }
 const language = () => { if (preference === 'auto' && !platform) apply() }
 w.addEventListener('storage', storage)
 w.addEventListener('focus', focus)
 w.addEventListener('languagechange', language)
 apply()
 if (w.vos_platform) void connect(w.vos_platform)
 else if (w.parent !== w) {
  const start = Date.now()
  timer = setInterval(() => {
   if (w.vos_platform) {
    clearInterval(timer)
    void connect(w.vos_platform)
   } else if (Date.now() - start >= 10000) clearInterval(timer)
  }, 50)
 }
 return {
  setPreference,
  get preference() { return preference },
  get locale() { return locale },
  dispose() {
   disposed = true
   if (timer) clearInterval(timer)
   if (typeof unsubscribe === 'function') unsubscribe()
   w.removeEventListener('storage', storage)
   w.removeEventListener('focus', focus)
   w.removeEventListener('languagechange', language)
  },
 }
}
