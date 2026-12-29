// Statistics by mailbox provider and source (spec 013).

import { apiFetch } from './http'

export type Period = '24h' | '7d' | '30d' | '90d'
export const PERIODS: { value: Period; label: string }[] = [
  { value: '24h', label: 'Last 24 hours' },
  { value: '7d', label: 'Last 7 days' },
  { value: '30d', label: 'Last 30 days' },
  { value: '90d', label: 'Last 90 days' },
]

export interface Counts {
  delivered: number
  bounced: number
  expired: number
  deferred: number
  complained: number
}

/** Rates are from 0 to 1, or null if they cannot be known. */
export interface RateRow extends Counts {
  provider?: string
  name?: string
  source?: string
  delivery_rate: number | null
  bounce_rate: number | null
  deferral_rate: number | null
  complaint_rate: number | null
  few: boolean
}

export interface RateReport {
  rows: RateRow[]
  total: RateRow
  /** Failed attempts are recorded since then. Null: not at all. */
  deferrals_since: string | null
  /** They were recorded for only a part of the time. */
  deferrals_partial: boolean
  updated_at: string | null
  /** Set while older mail is still being counted. */
  counted_from: string | null
}

export interface RuleReport {
  /** Most mail first. An empty rule is mail that no rule matched. */
  rows: (RateRow & { rule: string })[]
  deferrals_since: string | null
  updated_at: string | null
}

export async function fetchRuleStats(hours: number): Promise<RuleReport> {
  return (await apiFetch<{ data: RuleReport }>(`/analytics/routing-rules?hours=${hours}`)).data
}

export interface TimelinePoint extends Counts {
  at: string
}

export interface Reason {
  response: string
  kind: 'bounced' | 'expired' | 'deferred'
  count: number
}

export interface StatsQuery {
  period: Period
  provider?: string
  source?: string
}

async function get<T>(what: string, query: StatsQuery): Promise<T> {
  const params = new URLSearchParams({ period: query.period })
  if (query.provider) params.set('provider', query.provider)
  if (query.source) params.set('source', query.source)
  const reply = await apiFetch<{ data: T }>(`/analytics/${what}?${params.toString()}`)
  return reply.data
}

export const fetchProviders = (q: StatsQuery): Promise<RateReport> => get('providers', q)
export const fetchSources = (q: StatsQuery): Promise<RateReport> => get('sources', q)
export const fetchTimeline = (q: StatsQuery): Promise<TimelinePoint[]> => get('timeline', q)
export const fetchReasons = (q: StatsQuery): Promise<Reason[]> => get('reasons', q)

export const finished = (c: Counts): number => c.delivered + c.bounced + c.expired

/** `0.0004` with 1 digit is `<0.1%`: a problem never looks like zero. */
export function formatRate(rate: number, digits = 1): string {
  const smallest = 10 ** -digits
  const percent = rate * 100
  if (percent > 0 && percent < smallest) return `<${smallest}%`
  if (percent < 100 && percent > 100 - smallest) return `>${100 - smallest}%`
  return `${percent.toFixed(digits)}%`
}

export interface CoursePoint {
  at: Date
  messages: number
  /** Share of finished messages that bounced or expired; null without any. */
  failed: number | null
}

const HOUR_MS = 3_600_000

/** One point per hour or day (UTC) up to now, also where nothing was sent. */
export function course(points: TimelinePoint[], period: Period, now = Date.now()): CoursePoint[] {
  const step = period === '24h' ? HOUR_MS : 24 * HOUR_MS
  const steps = period === '24h' ? 24 : Number.parseInt(period, 10)
  const byTime = new Map(points.map((p) => [new Date(p.at).getTime(), p]))
  const last = Math.floor(now / step) * step
  return Array.from({ length: steps + 1 }, (_, i) => {
    const at = last - (steps - i) * step
    const point = byTime.get(at)
    const messages = point ? finished(point) : 0
    const failed = point && messages ? (point.bounced + point.expired) / messages : null
    return { at: new Date(at), messages, failed }
  })
}
