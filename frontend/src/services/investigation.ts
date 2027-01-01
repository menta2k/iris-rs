// One message from its submission to its last attempt (spec 041).

import { apiFetch } from './http'

export interface Named {
  name: string
  /** Whether the configuration of now has something of this name. */
  exists: boolean
}

export interface Attempt {
  number: number
  at: string
  peer: string | null
  vmta: string | null
  source_address: string | null
  code: number | null
  response: string | null
  cause: string | null
  result: 'deferred' | 'delivered' | 'failed'
}

export interface Investigation {
  message: {
    id: string
    recipient: string | null
    sender: string | null
    state: 'delivered' | 'failed' | 'waiting'
    finished: boolean
  }
  /** `facts`: noted for this message. `facts_now`: noted for new mail. */
  recording: { facts: boolean; facts_now: boolean }
  submission: {
    recorded: boolean
    via: string | null
    by: string | null
    client_address: string | null
    at: string | null
  }
  routing: {
    rule: Named | null
    /** True: no rule matched. False without a rule: not recorded. */
    no_rule: boolean
    group: Named | null
    /** True: routing chose none. False without a group: not recorded. */
    no_group: boolean
    vmta: Named | null
    source_address: string | null
    node: string | null
    provider: string | null
    config_version: { number: number; kept: boolean; current: boolean } | null
  }
  authentication: {
    /** Null: not recorded. */
    dkim: { signed: boolean; domain: string | null; selector: string | null; exists: boolean } | null
    return_address: string | null
  }
  delivery: {
    /** False: some attempts were not recorded. */
    complete: boolean
    attempt_count: number
    next_attempt: string | null
    attempts: Attempt[]
    steps: { at: string; record_type: string; node: string | null; response: string | null }[]
    result: {
      record_type: string
      at: string
      response: string | null
      code: number | null
      cause: string | null
    } | null
  }
}

export interface FilterValues {
  vmtas: string[]
  groups: string[]
  providers: string[]
  nodes: string[]
  config_versions: number[]
  /** The oldest message whose facts were noted. Null: none yet. */
  facts_since: string | null
}

export async function getInvestigation(messageId: string, signal?: AbortSignal): Promise<Investigation> {
  const reply = await apiFetch<{ data: Investigation }>(
    `/messages/${encodeURIComponent(messageId)}/investigation`,
    { signal },
  )
  return reply.data
}

export async function getFilterValues(): Promise<FilterValues> {
  return (await apiFetch<{ data: FilterValues }>('/messages/filters')).data
}

/** Where the page of a message is. */
export const investigationPath = (messageId: string): string =>
  `/operations/messages/${encodeURIComponent(messageId)}`

export const STATE_NAMES: Record<Investigation['message']['state'], string> = {
  delivered: 'Delivered',
  failed: 'Failed',
  waiting: 'Waiting',
}

export const RESULT_NAMES: Record<Attempt['result'], string> = {
  deferred: 'Temporary refusal',
  delivered: 'Delivered',
  failed: 'Refused',
}

export type MessageMode = 'search' | 'events'
type ViewQuery = Readonly<Record<string, unknown>>
const viewPaths = { search: '/operations/messages', events: '/operations/mail-logs' }
export const messageHours = [1, 6, 24, 168, 720, 2160] as const

export function messageMode(path: string): MessageMode | undefined {
  if (path === viewPaths.search) return 'search'
  if (path === viewPaths.events) return 'events'
}

function textQuery(query: ViewQuery, key: string): string {
  const value = query[key]
  return typeof value === 'string' ? value : ''
}

export function messageRange(query: ViewQuery): number {
  const hours = Number(textQuery(query, 'hours'))
  const days = Number(textQuery(query, 'days'))
  return messageHours.find(range => range === hours) ??
    messageHours.find(range => range >= 24 && range === days * 24) ?? 0
}

export function messageSince(query: ViewQuery, hours: number, mode: MessageMode, now = Date.now()): string | undefined {
  const since = textQuery(query, 'since')
  if (/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{3})?Z$/.test(since)) {
    const start = Date.parse(since)
    if (Number.isFinite(start) && start <= now && now - start <= 90 * 86_400_000) {
      return new Date(start).toISOString()
    }
  }
  if (!hours) return
  const hour = 3_600_000
  const end = mode === 'events' ? (Math.floor(now / hour) + 1) * hour : now
  return new Date(Math.min(now, end - hours * hour)).toISOString()
}

export function messageViewLink(target: MessageMode, source: ViewQuery, previous: ViewQuery, now = Date.now()) {
  const mode = target === 'events' ? 'search' : 'events'
  const sourceRange = messageRange(source)
  const hours = sourceRange || 168
  const since = messageSince(source, sourceRange || (mode === 'search' ? 168 : 0), mode, now)
  const recipient = textQuery(source, 'recipient')
  const query: Record<string, string> = {}
  for (const [key, value] of Object.entries(previous)) {
    if (typeof value === 'string' && !['recipient', 'days', 'hours', 'since', 'page'].includes(key)) query[key] = value
  }
  if (recipient) query.recipient = recipient
  if (since || sourceRange) query.hours = String(hours)
  if (since) query.since = since
  if (textQuery(previous, 'recipient') === recipient && messageRange(previous) === hours &&
      textQuery(previous, 'since') === (since ?? '') && /^[1-9]\d{0,6}$/.test(textQuery(previous, 'page'))) {
    query.page = textQuery(previous, 'page')
  }
  return { path: viewPaths[target], query }
}

export function eventMessageId<T extends { kumo_id?: unknown; id?: unknown }>(event: T): string | undefined {
  const id = typeof event.kumo_id === 'string' ? event.kumo_id : ''
  if (!id || id.trim() !== id || id.length > 512 || id === '.' || id === '..' ||
      Array.from(id).some(char => char.charCodeAt(0) < 33 || char.charCodeAt(0) === 127 ||
        (char.length === 1 && char.charCodeAt(0) >= 0xd800 && char.charCodeAt(0) <= 0xdfff))) return
  return id
}
