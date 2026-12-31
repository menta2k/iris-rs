import { apiFetch } from './http'

export type CauseMode = 'off' | 'watch' | 'on'

export interface CausePolicy {
  mode: CauseMode
  /** So many failures within the period suppress. 1: the first one does. */
  threshold: number
  /** Seconds; null exactly when the threshold is 1. */
  period_secs: number | null
  /** Seconds for the first, the second and every later suppression. 0: for good. */
  durations: number[]
  /** The same in words, such as "at once, for 30 days". */
  description?: string
}

export interface CauseRow {
  /** Such as `mailbox_full`. */
  cause: string
  label: string
  /** False: this cause never suppresses a recipient. */
  can_suppress: boolean
  policy: CausePolicy | null
  numbers: { failures: number; suppressed: number; would: number }
}

export interface CauseEvent {
  at: string
  cause: string
  /** An address, or `@domain` for a whole domain. */
  target: string
  /** False: only watched. */
  suppressed: boolean
  failures: number
  step: number
}

const BASE = '/suppression-causes'

export async function fetchCauses(): Promise<{ causes: CauseRow[]; days: number }> {
  const reply = await apiFetch<{ data: CauseRow[]; meta: { days: number } }>(BASE)
  return { causes: reply.data, days: reply.meta.days }
}
export async function fetchCauseEvents(): Promise<CauseEvent[]> {
  return (await apiFetch<{ data: CauseEvent[] }>(`${BASE}/events`)).data
}
export function saveCausePolicy(cause: string, policy: CausePolicy): Promise<unknown> {
  const { mode, threshold, period_secs, durations } = policy
  const body = { mode, threshold, durations, ...(threshold > 1 ? { period_secs } : {}) }
  return apiFetch(`${BASE}/${cause}`, { method: 'PUT', body })
}

/** `@example.com` stands for every address of the domain. */
export function targetText(target: string): string {
  return target.startsWith('@') ? `the whole domain ${target.slice(1)}` : target
}

/** The causes Iris tells apart; `unknown` is left out, as it is nothing to choose. */
export const CAUSE_LABELS: Record<string, string> = {
  domain_missing: 'Domain does not exist',
  mailbox_missing: 'Mailbox does not exist',
  mailbox_full: 'Mailbox full',
  mailbox_disabled: 'Mailbox disabled or inactive',
  content: 'Refused as spam or by policy',
  sender_blocked: 'Our IP or domain is blocked',
  temporary: 'Temporary problem',
}
/** In words; empty for no cause or one Iris did not recognise. */
export function causeLabel(cause: string | null | undefined): string {
  if (!cause || cause === 'unknown') return ''
  return CAUSE_LABELS[cause] ?? cause
}
