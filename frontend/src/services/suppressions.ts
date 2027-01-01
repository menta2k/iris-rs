import type { CauseEvent } from './suppressionCauses'
import { apiDownload, apiFetch } from './http'

export interface Suppression {
  id: string
  address: string
  mailclass: string
  reason: string
  source: string
  expires_at: string | null
  created_at: string
  active: boolean
}

export interface SuppressionFilter {
  search: string
  source: string
  reason: string
  state: '' | 'active' | 'expired'
}

export interface SuppressionPage {
  data: Suppression[]
  meta: { total: number; page: number; page_size: number }
}

export interface MailResult {
  at: string
  kind: string
  response: string
}

export interface SuppressionLookup {
  address: string
  suppressed: boolean
  /** In force first. */
  entries: Suppression[]
  cause: MailResult | null
  soft_bounces: { count: number; last_at: string } | null
  /** Counted by own rules. */
  rule_bounces: { pattern: string; count: number; limit: number; last_at: string }[]
  recent: MailResult[]
  decisions?: CauseEvent[]
  /** False: the user may not see Mail Logs. */
  mail_visible: boolean
}

export interface ImportResult {
  added: number
  updated: number
  unchanged: number
  refused: number
  errors: { line: number; reason: string }[]
}

export interface SuppressionBody {
  address: string
  mailclass: string
  reason: string
  ttl_secs: number
}

const SOURCES: Record<string, string> = {
  manual: 'By hand',
  import: 'Import',
  log: 'Bounce',
  dsn: 'Bounce message',
  fbl: 'Complaint',
  'log-import': 'Earlier version',
}
export const SOURCE_NAMES = Object.entries(SOURCES)
export const sourceName = (source: string): string => SOURCES[source] ?? source

function query(filter: SuppressionFilter, more: Record<string, string> = {}): string {
  const all = Object.entries({ ...filter, ...more }).filter(([, value]) => value)
  return new URLSearchParams(all).toString()
}

export function fetchSuppressions(
  filter: SuppressionFilter,
  page: number,
  pageSize: number,
): Promise<SuppressionPage> {
  return apiFetch(`/suppressions?${query(filter, { page: String(page), page_size: String(pageSize) })}`)
}

export async function lookupSuppression(address: string): Promise<SuppressionLookup> {
  const params = new URLSearchParams({ address })
  return (await apiFetch<{ data: SuppressionLookup }>(`/suppressions/lookup?${params}`)).data
}

export function addSuppression(body: SuppressionBody): Promise<unknown> {
  return apiFetch('/suppressions', { method: 'POST', body })
}

export function deleteSuppression(id: string): Promise<unknown> {
  return apiFetch(`/suppressions/${id}`, { method: 'DELETE' })
}

export async function importSuppressions(file: File, replace: boolean): Promise<ImportResult> {
  const path = `/suppressions/import?replace=${replace}`
  return (await apiFetch<{ data: ImportResult }>(path, { method: 'POST', body: file })).data
}

export function exportSuppressions(filter: SuppressionFilter): Promise<void> {
  return apiDownload(`/suppressions/export?${query(filter)}`, 'suppressions.csv')
}
