import { getStoredToken, handleUnauthorized } from './client'

export type SseStatus = 'connected' | 'reconnecting' | 'disconnected'

export interface SseSubscription {
  close: () => void
}

const INITIAL_RETRY_MS = 1500
const MAX_RETRY_MS = 30000

function appendNormalizedChunk(
  prevBuffer: string,
  chunk: string,
  prevEndedWithCr: boolean,
): { nextBuffer: string; endedWithCr: boolean } {
  if (!chunk) {
    return { nextBuffer: prevBuffer, endedWithCr: prevEndedWithCr }
  }
  let slice = chunk
  if (prevEndedWithCr && slice.startsWith('\n')) {
    slice = slice.slice(1)
  }
  const endedWithCr = slice.endsWith('\r')
  const normalized = slice.replace(/\r\n/g, '\n').replace(/\r/g, '\n')
  return {
    nextBuffer: prevBuffer + normalized,
    endedWithCr,
  }
}

export function connectSse(
  path: string,
  onMessage: (payload: unknown) => void,
  onStatus?: (status: SseStatus) => void,
): SseSubscription {
  let closed = false
  let controller: AbortController | null = null
  let timer: number | null = null
  let retryDelayMs = INITIAL_RETRY_MS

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

      retryDelayMs = INITIAL_RETRY_MS
      onStatus?.('connected')
      const reader = resp.body.getReader()
      const decoder = new TextDecoder()
      let buffer = ''
      let endedWithCr = false

      while (!closed) {
        const { value, done } = await reader.read()
        if (done) break
        const decoded = decoder.decode(value, { stream: true })
        const res = appendNormalizedChunk(buffer, decoded, endedWithCr)
        buffer = res.nextBuffer
        endedWithCr = res.endedWithCr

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
      const waitMs = retryDelayMs
      retryDelayMs = Math.min(retryDelayMs * 2, MAX_RETRY_MS)
      timer = window.setTimeout(start, waitMs)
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
