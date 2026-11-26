import { getStoredToken, handleUnauthorized } from './client'

export type SseStatus = 'connected' | 'reconnecting' | 'disconnected'

export interface SseSubscription {
  close: () => void
}

export function connectSse(
  path: string,
  onMessage: (payload: unknown) => void,
  onStatus?: (status: SseStatus) => void,
): SseSubscription {
  let closed = false
  let controller: AbortController | null = null
  let timer: number | null = null

  const start = async () => {
    if (closed) return
    const token = getStoredToken()
    if (!token) {
      onStatus?.('disconnected')
      return
    }

    controller = new AbortController()
    onStatus?.('reconnecting')

    try {
      const resp = await fetch(path, {
        headers: {
          Accept: 'text/event-stream',
          'X-XBot-Token': token,
        },
        signal: controller.signal,
      })

      if (resp.status === 401) {
        closed = true
        handleUnauthorized()
        onStatus?.('disconnected')
        return
      }

      if (!resp.ok || !resp.body) {
        throw new Error(`SSE HTTP ${resp.status}`)
      }

      onStatus?.('connected')
      const reader = resp.body.getReader()
      const decoder = new TextDecoder()
      let buffer = ''

      while (!closed) {
        const { value, done } = await reader.read()
        if (done) break
        buffer = (buffer + decoder.decode(value, { stream: true })).replace(/\r\n/g, '\n')

        let sepIdx = buffer.indexOf('\n\n')
        while (sepIdx !== -1) {
          const rawBlock = buffer.slice(0, sepIdx)
          buffer = buffer.slice(sepIdx + 2)
          for (const line of rawBlock.split('\n')) {
            if (line.startsWith('data:')) {
              const jsonText = line.slice(5).trim()
              if (jsonText) {
                try {
                  onMessage(JSON.parse(jsonText))
                } catch {
                  // ignore non-json comment frames
                }
              }
            }
          }
          sepIdx = buffer.indexOf('\n\n')
        }
      }
    } catch {
      if (closed) return
    }

    if (!closed) {
      onStatus?.('reconnecting')
      timer = window.setTimeout(start, 1500)
    }
  }

  void start()

  return {
    close() {
      closed = true
      if (timer !== null) {
        clearTimeout(timer)
      }
      controller?.abort()
      onStatus?.('disconnected')
    },
  }
}
