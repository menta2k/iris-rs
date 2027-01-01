// What the DMARC aggregate reports say together (the page "DMARC reports").

import { apiFetch } from './http'

export interface DmarcShare {
  name: string
  messages: number
  pass: number
}
export interface DmarcSource {
  ip: string
  total: number
  pass: number
  fail: number
}
export interface DmarcStats {
  total_messages: number
  dmarc_pass: number
  spf_pass: number
  dkim_pass: number
  dispositions: { label: string; count: number }[]
  top_sources: DmarcSource[]
  domains: DmarcShare[]
  /** Not narrowed by the chosen reporter. */
  reporters: DmarcShare[]
  /** By the day (UTC) the report's period began, oldest first. */
  series: DmarcShare[]
}
export interface DmarcFilter {
  domain: string
  reporter: string
  /** 0: all time. */
  days: number
}

export const DMARC_PERIODS = [
  { days: 0, label: 'All time' },
  { days: 7, label: 'Last 7 days' },
  { days: 30, label: 'Last 30 days' },
  { days: 90, label: 'Last 90 days' },
] as const

export async function fetchDmarcStats(filter: DmarcFilter, signal?: AbortSignal): Promise<DmarcStats> {
  const query = new URLSearchParams()
  if (filter.domain) query.set('domain', filter.domain)
  if (filter.reporter) query.set('reporter', filter.reporter)
  if (filter.days > 0) query.set('days', String(filter.days))
  const text = query.toString()
  const reply = await apiFetch<{ data: DmarcStats }>('/dmarc/stats' + (text ? '?' + text : ''), { signal })
  return reply.data
}

/** The share in percent with one decimal, or null without messages. */
export function passRate(pass: number, messages: number): number | null {
  return messages > 0 ? Math.round((pass / messages) * 1000) / 10 : null
}

/** A little failure is normal (forwarding, mailing lists); much of it is a problem. */
export function passLevel(rate: number | null): 'good' | 'low' | 'bad' | 'none' {
  if (rate === null) return 'none'
  return rate >= 95 ? 'good' : rate >= 85 ? 'low' : 'bad'
}

const day = (value: unknown): string => (typeof value === 'string' ? value.slice(0, 10) : '')

/** The cells of the report list that are made of more than one field. */
export function reportCell(row: Record<string, unknown>, column: string): string | undefined {
  if (column === 'received_at' && typeof row.received_at === 'string') {
    // To the minute, in UTC as the report periods are.
    return row.received_at.slice(0, 16).replace('T', ' ')
  }
  if (column === 'date_begin') {
    const [begin, end] = [day(row.date_begin), day(row.date_end)]
    return begin ? (end && end !== begin ? `${begin} → ${end}` : begin) : undefined
  }
  if (column === 'policy_p' && typeof row.policy_p === 'string' && row.policy_p) {
    const pct = typeof row.policy_pct === 'number' && row.policy_pct !== 100 ? ` · ${row.policy_pct}%` : ''
    return `p=${row.policy_p}${pct}`
  }
  return undefined
}
