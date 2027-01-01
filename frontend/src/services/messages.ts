// Find a message and see what happened to it (spec 012).

import { moveNote } from './queueMoves'
import { apiFetch } from './http'

export interface Message {
  message_id: string
  sender: string | null
  recipient: string | null
  domain: string | null
  /** The type of its result, or `Queued`. */
  status: string
  last_event_at: string
  attempts: number | null
  response: string | null
  egress_source: string | null
  /** Empty: no rule matched. Null: not known. */
  routing_rule?: string | null
}

export type EntryKind =
  | 'reception'
  | 'attempt'
  | 'result'
  | 'bounce_message'
  | 'complaint'
  | 'other'

export interface MessageEntry {
  at: string
  kind: EntryKind
  type: string
  attempt: number | null
  response: string | null
  /** Why it failed, such as `mailbox_full`. */
  cause?: string | null
  egress_source: string | null
  peer: string | null
  node: string | null
}

export interface MessageTimeline {
  message: Message
  events: MessageEntry[]
  /** Whether receptions and failed attempts are being recorded. */
  details_recorded: boolean
}

export interface MessageSearch {
  recipient?: string
  sender?: string
  message_id?: string
  from?: string
  to?: string
  page?: number
  page_size?: number
  /** How it was handled (spec 041). */
  submitted_by?: string
  source_address?: string
  vmta?: string
  group?: string
  provider?: string
  node?: string
  /** A code (`421`) or a class (`4xx`). */
  response_code?: string
  attempts_min?: number | string
  attempts_max?: number | string
  config_version?: number | string
}

export interface SearchMeta {
  page: number
  page_size: number
  has_more: boolean
  /** So much matched that only the newest was looked at. */
  truncated: boolean
  /** A filter was on a fact that only newer messages have. */
  needs_facts?: boolean
  /** The oldest message that has those facts. Null: none yet. */
  facts_since?: string | null
}

export interface StorageEstimate {
  messages_per_day: number
  bytes_per_event: number
  bytes_per_day_min: number
  bytes_per_day_max: number
  retention_days: number | null
  current_bytes: number
}

export async function searchMessages(
  search: MessageSearch,
): Promise<{ data: Message[]; meta: SearchMeta }> {
  const params = new URLSearchParams()
  for (const [key, value] of Object.entries(search)) {
    if (value !== undefined && value !== '') params.set(key, String(value))
  }
  return apiFetch(`/messages?${params}`)
}

export async function getTimeline(messageId: string): Promise<MessageTimeline> {
  const reply = await apiFetch<{ data: MessageTimeline }>(
    `/messages/${encodeURIComponent(messageId)}`,
  )
  return reply.data
}

export async function getStorageEstimate(): Promise<StorageEstimate> {
  return (await apiFetch<{ data: StorageEstimate }>('/messages/storage-estimate')).data
}

/** The routing rule of a message, in words. */
export const ruleName = (rule: string | null | undefined): string =>
  rule === '' ? 'No rule matched' : (rule ?? '—')

/** Badge class of a message status. */
export function statusBadge(status: string): string {
  if (status === 'Delivery') return 'badge-ok'
  if (status === 'Queued') return 'badge-warn'
  return 'badge-bad'
}

const STATUS_NAMES: Record<string, string> = {
  Delivery: 'Delivered',
  Bounce: 'Bounced',
  Expiration: 'Expired',
  AdminBounce: 'Discarded by an administrator',
  Rejection: 'Refused on arrival',
  Queued: 'Waiting',
}
export const statusName = (status: string): string => STATUS_NAMES[status] ?? status

const EVENT_NAMES: Record<string, string> = {
  Reception: 'Received',
  TransientFailure: 'Attempt failed',
  Delayed: 'Delayed',
  AdminRebind: 'Requeued by an administrator',
  DeferredInjectionRebind: 'Queued',
  XferOut: 'Moved to another node',
  XferIn: 'Arrived from another node',
}

export function entryTitle(entry: MessageEntry): string {
  if (entry.kind === 'bounce_message') return 'Bounce message received'
  if (entry.kind === 'complaint') return 'Complaint received'
  if (entry.type === 'AdminRebind' && moveNote(entry.response)) return 'Moved by an administrator'
  const name = EVENT_NAMES[entry.type] ?? statusName(entry.type)
  return entry.attempt ? `${name} (attempt ${entry.attempt})` : name
}

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB']
export function formatBytes(bytes: number): string {
  let value = bytes
  let unit = 0
  while (value >= 1000 && unit < UNITS.length - 1) {
    value /= 1000
    unit += 1
  }
  return `${value < 10 && unit > 0 ? value.toFixed(1) : Math.round(value)} ${UNITS[unit]}`
}
