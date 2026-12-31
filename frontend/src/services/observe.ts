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
  /** Its name at that time. Empty: no rule matched. Null: not known. */
  routing_rule?: string | null
  diagnostic: string | null
  response: string | null
  /** Why it failed, such as `mailbox_full`; null for a delivery or when not recognised. */
  cause?: string | null
  next_attempt: string | null
  occurred_at: string
}

export interface PageMeta {
  total: number
  page: number
  page_size: number
}

export interface MailFilter {
  q?: string
  since?: string
  source?: string
  kind?: string
  domain?: string
  recipient?: string
  classification?: string
  /** Such as `mailbox_full`. */
  cause?: string
  rule?: string
  /** `true`: only mail that no routing rule matched. */
  no_rule?: string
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

import { listPage, type ListParams } from './paging'

export const listWorkerErrors = (params: ListParams) => listPage<WorkerError>('/worker-errors', params)

export type StreamState = 'off' | 'connecting' | 'live' | 'retrying' | 'unauthorized' | 'forbidden' | 'failed'

export function streamEvents(
  onEvent: (event: Record<string, unknown>) => void,
  onState: (state: StreamState) => void,
): () => void {
  const controller = new AbortController()
  const { signal } = controller
  let timer: ReturnType<typeof setTimeout> | undefined
  let delay = 1000
  let reader: ReadableStreamDefaultReader<Uint8Array> | undefined

  async function connect() {
    onState('connecting')
    let opened: number | undefined
    try {
      const token = getToken()
      const response = await fetch('/api/v1/events/stream', {
        headers: token ? { authorization: `Bearer ${token}` } : {},
        signal,
      })
      const mime = response.headers.get('content-type')?.split(';')[0].trim().toLowerCase()
      if (signal.aborted || !response.ok || mime !== 'text/event-stream' || !response.body) {
        void response.body?.cancel().catch(() => {})
        if (signal.aborted) return
        if (response.status === 401 || response.status === 403) {
          if (response.status === 401 && token && token === getToken()) {
            window.dispatchEvent(new Event('iris:expired'))
          }
          onState(response.status === 401 ? 'unauthorized' : 'forbidden')
          return
        }
        if (response.status !== 429 && response.status < 500) {
          onState('failed')
          return
        }
        throw new Error('Temporary stream failure')
      }
      reader = response.body.getReader()
      opened = Date.now()
      onState('live')
      const decoder = new TextDecoder()
      let buffer = ''
      while (!signal.aborted) {
        const { done, value } = await reader.read()
        if (done || signal.aborted) break
        buffer += decoder.decode(value, { stream: true })
        const frames = buffer.split(/\r?\n\r?\n/)
        buffer = frames.pop() ?? ''
        for (const frame of frames) {
          const line = frame.split('\n').find(l => l.startsWith('data:'))
          if (!line || signal.aborted) continue
          try {
            const event = JSON.parse(line.slice(5))
            if (event?.topic === 'mail') onEvent(event)
          } catch {
            // Ignore malformed frames.
          }
        }
      }
    } catch {
      // Transport failures and clean EOF both require a fresh connection.
    } finally {
      reader?.releaseLock()
      reader = undefined
    }
    if (signal.aborted) return
    if (opened !== undefined && Date.now() - opened >= 30000) delay = 1000
    onState('retrying')
    timer = setTimeout(connect, delay)
    delay = Math.min(delay * 2, 30000)
  }

  void connect()
  return () => {
    clearTimeout(timer)
    controller.abort()
    void reader?.cancel().catch(() => {})
    onState('off')
  }
}
