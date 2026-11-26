const TOKEN_KEY = 'xbot_token'

export function getStoredToken(): string {
  return localStorage.getItem(TOKEN_KEY) || ''
}

export function setStoredToken(token: string): void {
  if (token) {
    localStorage.setItem(TOKEN_KEY, token)
  } else {
    localStorage.removeItem(TOKEN_KEY)
  }
}

let onUnauthorizedHook: (() => void) | null = null

export function setUnauthorizedHook(fn: () => void): void {
  onUnauthorizedHook = fn
}

export function handleUnauthorized(): void {
  setStoredToken('')
  if (onUnauthorizedHook) {
    onUnauthorizedHook()
  }
}

export async function apiFetch<T>(
  path: string,
  init: RequestInit = {},
): Promise<T> {
  const headers = new Headers(init.headers || {})
  const token = getStoredToken()
  if (token) {
    headers.set('X-XBot-Token', token)
  }
  if (init.body && typeof init.body === 'string' && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json')
  }

  const resp = await fetch(path, { ...init, headers })
  if (resp.status === 401 && path !== '/api/login') {
    handleUnauthorized()
    throw new Error('会话已失效，请重新登录')
  }

  const text = await resp.text()
  let data: Record<string, unknown> = {}
  if (text) {
    try {
      const parsed: unknown = JSON.parse(text)
      if (parsed && typeof parsed === 'object') {
        data = parsed as Record<string, unknown>
      }
    } catch {
      if (!resp.ok) {
        const snippet = text.trim().slice(0, 120)
        throw new Error(
          snippet
            ? `请求失败 (HTTP ${resp.status}): ${snippet}`
            : `请求失败 (HTTP ${resp.status})`,
        )
      }
      throw new Error(`服务端返回了非 JSON 响应 (HTTP ${resp.status})`)
    }
  }
  if (!resp.ok) {
    const msg =
      typeof data.message === 'string' && data.message
        ? data.message
        : `请求失败 (HTTP ${resp.status})`
    throw new Error(msg)
  }
  return data as T
}
