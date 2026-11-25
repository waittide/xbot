import { reactive } from 'vue'
import { apiFetch, getStoredToken, setStoredToken } from '../api/client'
import { connectSse, type SseStatus, type SseSubscription } from '../api/sse'
import type {
  AccountSummary,
  ConnectionSummary,
  QrLoginSession,
  UiAppearance,
} from '../api/types'

export interface ToastItem {
  id: number
  text: string
  kind: 'success' | 'error' | 'info'
}

export const appStore = reactive({
  token: getStoredToken(),
  mustChangePassword: false,
  sseStatus: 'disconnected' as SseStatus,
  accounts: [] as AccountSummary[],
  connections: [] as ConnectionSummary[],
  qrSession: null as QrLoginSession | null,
  selectedDebugAction: '',
  appearance: {
    mode: 'system',
    accent: '#8561bd',
    pureBlack: false,
    sidebarPinned: false,
  } as UiAppearance,
  toasts: [] as ToastItem[],
})

let toastIdSeq = 1
let stateSub: SseSubscription | null = null

export function pushToast(
  text: string,
  kind: 'success' | 'error' | 'info' = 'info',
): void {
  const id = toastIdSeq++
  appStore.toasts.push({ id, text, kind })
  window.setTimeout(() => {
    const idx = appStore.toasts.findIndex((t) => t.id === id)
    if (idx !== -1) appStore.toasts.splice(idx, 1)
  }, 3400)
}

export function applyAppearanceToDom(app: UiAppearance): void {
  const root = document.documentElement
  root.style.setProperty('--primary', app.accent || '#8561bd')

  const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches
  const isDark = app.mode === 'dark' || (app.mode === 'system' && prefersDark)

  root.classList.toggle('dark', isDark)
  root.classList.toggle('oled', isDark && app.pureBlack)
}

export async function loadPublicAppearance(): Promise<void> {
  try {
    const res = await apiFetch<{ appearance: UiAppearance }>('/api/ui/public')
    if (res.appearance) {
      Object.assign(appStore.appearance, res.appearance)
      applyAppearanceToDom(appStore.appearance)
    }
  } catch {
    applyAppearanceToDom(appStore.appearance)
  }
}

export async function saveAppearance(next: Partial<UiAppearance>): Promise<void> {
  Object.assign(appStore.appearance, next)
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

export async function refreshAccountsAndConnections(): Promise<void> {
  if (!appStore.token) return
  const [accRes, connRes] = await Promise.all([
    apiFetch<{ list: AccountSummary[] }>('/api/accounts'),
    apiFetch<{ list: ConnectionSummary[] }>('/api/connections'),
  ])
  appStore.accounts = accRes.list || []
  appStore.connections = connRes.list || []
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
      } else if (obj.resource === 'qrcode' && obj.data) {
        appStore.qrSession = obj.data as QrLoginSession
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
  if (token) {
    startRealtimeStateStream()
  } else {
    stopRealtimeStateStream()
    appStore.accounts = []
    appStore.connections = []
  }
}
