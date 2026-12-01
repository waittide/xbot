import { reactive } from 'vue'
import { apiFetch, getStoredToken, setStoredToken } from '../api/client'
import { connectSse, type SseStatus, type SseSubscription } from '../api/sse'
import type {
  AccountSummary,
  AuthState,
  ConnectionSummary,
  GlobalSettingsResponse,
  ProtocolDescriptor,
  UiAppearance,
  UpdateGlobalSettingsRequest,
} from '../api/types'

export interface ToastItem {
  id: number
  text: string
  kind: 'success' | 'error' | 'info'
}

const APPEARANCE_CACHE_KEY = 'xbot_appearance_cache'

const DEFAULT_APPEARANCE: UiAppearance = {
  mode: 'system',
  accent: '#0b57d0',
  pureBlack: false,
  sidebarPinned: false,
}

function readCachedAppearance(): UiAppearance {
  if (typeof window === 'undefined') return { ...DEFAULT_APPEARANCE }
  try {
    const raw = localStorage.getItem(APPEARANCE_CACHE_KEY)
    if (!raw) return { ...DEFAULT_APPEARANCE }
    const parsed = JSON.parse(raw) as Partial<UiAppearance>
    return {
      mode:
        parsed.mode === 'light' || parsed.mode === 'dark' || parsed.mode === 'system'
          ? parsed.mode
          : DEFAULT_APPEARANCE.mode,
      accent:
        typeof parsed.accent === 'string' && parsed.accent.trim()
          ? parsed.accent
          : DEFAULT_APPEARANCE.accent,
      pureBlack: Boolean(parsed.pureBlack),
      sidebarPinned: Boolean(parsed.sidebarPinned),
    }
  } catch {
    return { ...DEFAULT_APPEARANCE }
  }
}

function writeCachedAppearance(appearance: UiAppearance): void {
  if (typeof window === 'undefined') return
  try {
    localStorage.setItem(APPEARANCE_CACHE_KEY, JSON.stringify(appearance))
  } catch {
    // ignore storage quota errors
  }
}

export const appStore = reactive({
  token: getStoredToken(),
  mustChangePassword: false,
  isDark:
    typeof window !== 'undefined'
      ? window.matchMedia('(prefers-color-scheme: dark)').matches
      : false,
  sseStatus: 'disconnected' as SseStatus,
  protocols: [] as ProtocolDescriptor[],
  accounts: [] as AccountSummary[],
  connections: [] as ConnectionSummary[],
  globalSettings: null as GlobalSettingsResponse | null,
  appearance: readCachedAppearance(),
  toasts: [] as ToastItem[],
})

let toastIdSeq = 1
let stateSub: SseSubscription | null = null
let mediaQueryBound = false
let initialLoadPromise: Promise<void> | null = null

export function pushToast(
  text: string,
  kind: 'success' | 'error' | 'info' = 'info',
): void {
  const id = toastIdSeq++
  appStore.toasts.push({ id, text, kind })
  window.setTimeout(() => {
    dismissToast(id)
  }, 3200)
}

export function dismissToast(id: number): void {
  const idx = appStore.toasts.findIndex((t) => t.id === id)
  if (idx !== -1) appStore.toasts.splice(idx, 1)
}

function hexToOklch(hex: string): { l: number; c: number; h: number } {
  const clean = hex.replace('#', '').trim()
  const full =
    clean.length === 3
      ? clean
          .split('')
          .map((ch) => ch + ch)
          .join('')
      : clean.padEnd(6, '0').slice(0, 6)

  const r8 = Number.parseInt(full.slice(0, 2), 16) / 255
  const g8 = Number.parseInt(full.slice(2, 4), 16) / 255
  const b8 = Number.parseInt(full.slice(4, 6), 16) / 255

  const toLinear = (v: number) =>
    v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4

  const r = toLinear(Number.isFinite(r8) ? r8 : 0.04)
  const g = toLinear(Number.isFinite(g8) ? g8 : 0.34)
  const b = toLinear(Number.isFinite(b8) ? b8 : 0.82)

  const l_ = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
  const m_ = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
  const s_ = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)

  const L = 0.2104542553 * l_ + 0.793617785 * m_ - 0.0040720468 * s_
  const a = 1.9779984951 * l_ - 2.428592205 * m_ + 0.4505937099 * s_
  const bVal = 0.0259040371 * l_ + 0.7827717662 * m_ - 0.808675766 * s_

  const C = Math.hypot(a, bVal)
  let H = (Math.atan2(bVal, a) * 180) / Math.PI
  if (H < 0) H += 360

  return { l: L, c: C, h: Number.isFinite(H) ? H : 258 }
}

function tone(l: number, c: number, h: number): string {
  return `oklch(${(l * 100).toFixed(1)}% ${c.toFixed(4)} ${h.toFixed(1)})`
}

export function applyAppearanceToDom(app: UiAppearance): void {
  const root = document.documentElement
  const seedHex = app.accent || '#0b57d0'
  const { c: rawC, h } = hexToOklch(seedHex)
  const pChroma = Math.max(0.135, Math.min(0.2, rawC))
  const sChroma = 0.034
  const tHue = (h + 56) % 360
  const tChroma = 0.068

  const mql = window.matchMedia('(prefers-color-scheme: dark)')
  if (!mediaQueryBound) {
    mediaQueryBound = true
    mql.addEventListener('change', () => {
      if (appStore.appearance.mode === 'system') {
        applyAppearanceToDom(appStore.appearance)
      }
    })
  }

  const isDark = app.mode === 'dark' || (app.mode === 'system' && mql.matches)
  const isOled = isDark && app.pureBlack
  appStore.isDark = isDark

  root.classList.toggle('dark', isDark)
  root.classList.toggle('oled', isOled)

  const vars: Record<string, string> = isDark
    ? {
        '--md-sys-color-primary': tone(0.8, pChroma * 0.76, h),
        '--md-sys-color-on-primary': tone(0.23, pChroma * 0.48, h),
        '--md-sys-color-primary-container': tone(0.34, pChroma * 0.65, h),
        '--md-sys-color-on-primary-container': tone(0.91, pChroma * 0.32, h),
        '--md-sys-color-secondary': tone(0.81, sChroma, h),
        '--md-sys-color-on-secondary': tone(0.24, sChroma * 0.9, h),
        '--md-sys-color-secondary-container': tone(0.34, sChroma * 1.1, h),
        '--md-sys-color-on-secondary-container': tone(0.91, sChroma * 0.85, h),
        '--md-sys-color-tertiary': tone(0.82, tChroma, tHue),
        '--md-sys-color-on-tertiary': tone(0.24, tChroma * 0.75, tHue),
        '--md-sys-color-tertiary-container': tone(0.35, tChroma * 0.85, tHue),
        '--md-sys-color-on-tertiary-container': tone(0.91, tChroma * 0.55, tHue),
        '--md-sys-color-error': '#f2b8b5',
        '--md-sys-color-on-error': '#601410',
        '--md-sys-color-error-container': '#8c1d18',
        '--md-sys-color-on-error-container': '#f9dedc',
        '--md-sys-color-ok': tone(0.8, 0.11, 148),
        '--md-sys-color-ok-container': tone(0.31, 0.08, 148),
        '--md-sys-color-on-ok-container': tone(0.91, 0.06, 148),
        '--md-sys-color-warn': tone(0.82, 0.12, 78),
        '--md-sys-color-warn-container': tone(0.34, 0.08, 78),
        '--md-sys-color-on-warn-container': tone(0.91, 0.06, 78),
        '--md-sys-color-surface': isOled ? '#000000' : tone(0.16, 0.008, h),
        '--md-sys-color-surface-dim': isOled ? '#000000' : tone(0.14, 0.008, h),
        '--md-sys-color-surface-bright': tone(0.28, 0.012, h),
        '--md-sys-color-surface-container-lowest': isOled ? '#000000' : tone(0.12, 0.006, h),
        '--md-sys-color-surface-container-low': isOled ? tone(0.15, 0.008, h) : tone(0.19, 0.01, h),
        '--md-sys-color-surface-container': isOled ? tone(0.18, 0.01, h) : tone(0.215, 0.011, h),
        '--md-sys-color-surface-container-high': tone(0.26, 0.013, h),
        '--md-sys-color-surface-container-highest': tone(0.31, 0.015, h),
        '--md-sys-color-on-surface': tone(0.91, 0.008, h),
        '--md-sys-color-surface-variant': tone(0.33, 0.018, h),
        '--md-sys-color-on-surface-variant': tone(0.79, 0.016, h),
        '--md-sys-color-outline': tone(0.61, 0.016, h),
        '--md-sys-color-outline-variant': tone(0.34, 0.016, h),
        '--md-sys-color-inverse-surface': tone(0.91, 0.008, h),
        '--md-sys-color-inverse-on-surface': tone(0.22, 0.01, h),
        '--md-sys-color-inverse-primary': tone(0.45, pChroma, h),
      }
    : {
        '--md-sys-color-primary': tone(0.46, pChroma, h),
        '--md-sys-color-on-primary': '#ffffff',
        '--md-sys-color-primary-container': tone(0.905, pChroma * 0.34, h),
        '--md-sys-color-on-primary-container': tone(0.2, pChroma * 0.45, h),
        '--md-sys-color-secondary': tone(0.45, sChroma * 1.1, h),
        '--md-sys-color-on-secondary': '#ffffff',
        '--md-sys-color-secondary-container': tone(0.91, sChroma, h),
        '--md-sys-color-on-secondary-container': tone(0.21, sChroma * 1.05, h),
        '--md-sys-color-tertiary': tone(0.45, tChroma * 1.05, tHue),
        '--md-sys-color-on-tertiary': '#ffffff',
        '--md-sys-color-tertiary-container': tone(0.91, tChroma * 0.65, tHue),
        '--md-sys-color-on-tertiary-container': tone(0.21, tChroma * 0.75, tHue),
        '--md-sys-color-error': '#b3261e',
        '--md-sys-color-on-error': '#ffffff',
        '--md-sys-color-error-container': '#f9dedc',
        '--md-sys-color-on-error-container': '#410e0b',
        '--md-sys-color-ok': tone(0.46, 0.13, 148),
        '--md-sys-color-ok-container': tone(0.92, 0.055, 148),
        '--md-sys-color-on-ok-container': tone(0.24, 0.075, 148),
        '--md-sys-color-warn': tone(0.48, 0.13, 78),
        '--md-sys-color-warn-container': tone(0.92, 0.065, 78),
        '--md-sys-color-on-warn-container': tone(0.26, 0.07, 78),
        '--md-sys-color-surface': tone(0.985, 0.005, h),
        '--md-sys-color-surface-dim': tone(0.88, 0.008, h),
        '--md-sys-color-surface-bright': tone(0.988, 0.004, h),
        '--md-sys-color-surface-container-lowest': '#ffffff',
        '--md-sys-color-surface-container-low': tone(0.964, 0.007, h),
        '--md-sys-color-surface-container': tone(0.944, 0.009, h),
        '--md-sys-color-surface-container-high': tone(0.924, 0.011, h),
        '--md-sys-color-surface-container-highest': tone(0.9, 0.013, h),
        '--md-sys-color-on-surface': tone(0.19, 0.01, h),
        '--md-sys-color-surface-variant': tone(0.905, 0.016, h),
        '--md-sys-color-on-surface-variant': tone(0.39, 0.018, h),
        '--md-sys-color-outline': tone(0.54, 0.018, h),
        '--md-sys-color-outline-variant': tone(0.82, 0.014, h),
        '--md-sys-color-inverse-surface': tone(0.24, 0.01, h),
        '--md-sys-color-inverse-on-surface': tone(0.95, 0.006, h),
        '--md-sys-color-inverse-primary': tone(0.8, pChroma * 0.76, h),
      }

  for (const [k, v] of Object.entries(vars)) {
    root.style.setProperty(k, v)
  }
}

export function hydrateCachedAppearance(): void {
  if (typeof document === 'undefined') return
  applyAppearanceToDom(appStore.appearance)
}

export async function loadPublicAppearance(): Promise<void> {
  try {
    const res = await apiFetch<{ appearance: UiAppearance }>('/api/ui/public')
    if (res.appearance) {
      Object.assign(appStore.appearance, res.appearance)
      writeCachedAppearance(appStore.appearance)
    }
  } catch {
    // fallback
  }
  applyAppearanceToDom(appStore.appearance)
}

export async function saveAppearance(next: Partial<UiAppearance>): Promise<void> {
  Object.assign(appStore.appearance, next)
  writeCachedAppearance(appStore.appearance)
  applyAppearanceToDom(appStore.appearance)
  if (!appStore.token) return
  try {
    await apiFetch('/api/ui', {
      method: 'POST',
      body: JSON.stringify({ appearance: appStore.appearance }),
    })
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '保存外观配置失败', 'error')
  }
}

export async function loadGlobalSettings(): Promise<GlobalSettingsResponse | null> {
  if (!appStore.token) return null
  try {
    const res = await apiFetch<GlobalSettingsResponse>('/api/settings/global')
    appStore.globalSettings = res
    return res
  } catch {
    return null
  }
}

export async function ensureGlobalSettingsLoaded(): Promise<GlobalSettingsResponse | null> {
  if (appStore.globalSettings) return appStore.globalSettings
  return loadGlobalSettings()
}

export async function saveGlobalSettings(
  payload: UpdateGlobalSettingsRequest,
): Promise<GlobalSettingsResponse> {
  const res = await apiFetch<GlobalSettingsResponse>('/api/settings/global', {
    method: 'POST',
    body: JSON.stringify(payload),
  })
  appStore.globalSettings = res
  return res
}

export async function refreshAuthState(): Promise<AuthState | null> {
  if (!appStore.token) return null
  const res = await apiFetch<AuthState>('/api/auth/state')
  appStore.mustChangePassword = Boolean(res.mustChangePassword)
  return res
}

export async function refreshAccountsAndConnections(): Promise<void> {
  if (!appStore.token) return
  const [protoRes, accRes, connRes] = await Promise.all([
    apiFetch<{ list: ProtocolDescriptor[] }>('/api/protocols'),
    apiFetch<{ list: AccountSummary[] }>('/api/accounts'),
    apiFetch<{ list: ConnectionSummary[] }>('/api/connections'),
  ])
  appStore.protocols = protoRes.list || []
  appStore.accounts = accRes.list || []
  appStore.connections = connRes.list || []
}

export function ensureAccountsLoaded(): Promise<void> {
  if (!appStore.token) return Promise.resolve()
  if (appStore.protocols.length > 0) return Promise.resolve()
  if (!initialLoadPromise) {
    initialLoadPromise = refreshAccountsAndConnections().finally(() => {
      initialLoadPromise = null
    })
  }
  return initialLoadPromise
}

export function startRealtimeStateStream(): void {
  stopRealtimeStateStream()
  if (!appStore.token) return

  stateSub = connectSse(
    '/api/state/stream',
    (msg) => {
      const obj = msg as { resource?: string; data?: unknown }
      if (obj.resource === 'accounts' && Array.isArray(obj.data)) {
        appStore.accounts = obj.data as AccountSummary[]
      } else if (obj.resource === 'connections' && Array.isArray(obj.data)) {
        appStore.connections = obj.data as ConnectionSummary[]
      }
    },
    (st) => {
      appStore.sseStatus = st
    },
  )
}

export function stopRealtimeStateStream(): void {
  stateSub?.close()
  stateSub = null
}

export function setAuthSession(token: string, mustChange = false): void {
  appStore.token = token
  appStore.mustChangePassword = mustChange
  setStoredToken(token)
  initialLoadPromise = null
  if (token) {
    startRealtimeStateStream()
  } else {
    stopRealtimeStateStream()
    appStore.protocols = []
    appStore.accounts = []
    appStore.connections = []
    appStore.globalSettings = null
  }
}
