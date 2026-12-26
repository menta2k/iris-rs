// US3 observation API + a fetch-based SSE reader (native EventSource cannot
// send the Authorization header our RBAC-gated stream requires).

import { apiFetch } from './http'
import { getToken } from './token'

export interface MailRecord {
  id: string
  kumo_id: string
  type: string
  recipient: string | null
  sender: string | null
  domain: string | null
  mailclass: string | null
  classification: string | null
  egress_source: string | null
  diagnostic: string | null
  response: string | null
  next_attempt: string | null
  occurred_at: string
}

export interface PageMeta {
  total: number
  page: number
  page_size: number
}

export interface MailFilter {
  kind?: string
  domain?: string
  recipient?: string
  classification?: string
  page?: number
  page_size?: number
}

function queryString(filter: MailFilter): string {
  const params = new URLSearchParams()
  for (const [key, value] of Object.entries(filter)) {
    if (value !== undefined && value !== '') params.set(key, String(value))
  }
  const s = params.toString()
  return s ? `?${s}` : ''
}

export async function listMail(
  filter: MailFilter = {},
): Promise<{ data: MailRecord[]; meta: PageMeta }> {
  return apiFetch(`/mail-records${queryString(filter)}`)
}

export interface WorkerStatus {
  node_id: string
  worker: string
  state: string
  /** Silent for over a minute without having stopped. */
  stalled: boolean
  heartbeat_at: string
  last_success_at: string | null
  restarts: number
  last_error: string | null
  started_at: string
}

export interface StreamStatus {
  stream: string
  /** null when the server cannot tell. */
  waiting: number | null
  unacknowledged: number
  oldest_age_secs: number | null
  dead_lettered: number
}

export interface Processing {
  workers: WorkerStatus[]
  streams: StreamStatus[]
  /** Why the streams cannot be read; then `streams` is empty. */
  streams_error: string | null
  healthy: boolean
}

export async function getProcessing(): Promise<{ data: Processing }> {
  return apiFetch('/workers')
}

export interface WorkerError {
  id: string
  worker: string
  error: string
  context: unknown
  occurred_at: string
}

export async function listWorkerErrors(): Promise<{ data: WorkerError[]; meta: PageMeta }> {
  return apiFetch('/worker-errors')
}

/**
 * Subscribe to the live event stream. Returns an abort function. `onEvent` is
 * called with each parsed JSON event payload.
 */
export function streamEvents(
  onEvent: (event: Record<string, unknown>) => void,
): () => void {
  const controller = new AbortController()
  const token = getToken()

  void (async () => {
    try {
      const response = await fetch('/api/v1/events/stream', {
        headers: token ? { authorization: `Bearer ${token}` } : {},
        signal: controller.signal,
      })
      if (!response.body) return
      const reader = response.body.getReader()
      const decoder = new TextDecoder()
      let buffer = ''
      for (;;) {
        const { done, value } = await reader.read()
        if (done) break
        buffer += decoder.decode(value, { stream: true })
        const frames = buffer.split('\n\n')
        buffer = frames.pop() ?? ''
        for (const frame of frames) {
          const line = frame.split('\n').find((l) => l.startsWith('data:'))
          if (!line) continue
          try {
            onEvent(JSON.parse(line.slice('data:'.length).trim()))
          } catch {
            // ignore keep-alive / non-JSON frames
          }
        }
      }
    } catch {
      // aborted or network error — the caller re-subscribes on remount
    }
  })()

  return () => controller.abort()
}
