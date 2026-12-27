import { apiFetch } from './http'

export type Severity = 'info' | 'warning' | 'critical'
export type IncidentState = 'pending' | 'open' | 'resolved'

export interface AlertKind {
  kind: string
  title: string
  description: string
  limit: { label: string; min: number; max: number; default: number } | null
  /** Whether by, provider, source and min_messages apply. */
  rate: boolean
  days: boolean
}

export interface AlertParams {
  limit?: number
  by?: 'provider' | 'source'
  provider?: string
  source?: string
  min_messages?: number
  days?: number
}

export interface AlertRuleBody {
  name: string
  kind: string
  params: AlertParams
  severity: Severity
  for_secs: number
  /** null: no reminders. */
  repeat_secs: number | null
  channels: string[]
  enabled: boolean
}

export interface AlertRule extends AlertRuleBody {
  id: string
}

export interface AlertRules {
  data: AlertRule[]
  meta: {
    channels: { id: string; name: string; enabled: boolean }[]
    notifications: { mode: 'live' | 'simulated' | 'disabled'; reason: string | null }
  }
}

export interface Incident {
  id: number
  rule_id: string | null
  rule: string
  subject: string
  state: IncidentState
  severity: Severity
  summary: string
  value: number | null
  started_at: string
  opened_at: string | null
  resolved_at: string | null
  acknowledged_by: string | null
  acknowledged_at: string | null
  silenced: boolean
}

export interface IncidentDetail extends Incident {
  events: { at: string; kind: string; actor: string | null; text: string }[]
  /** What was changed around it. */
  context: { at: string; kind: string; text: string; version?: number }[]
}

export interface Silence {
  id: string
  rule_id: string | null
  subject: string | null
  until: string
  reason: string
  created_by: string
  created_at: string
}

export interface AlertSummary {
  critical: number
  warning: number
  info: number
  unacknowledged: number
}

const BASE = '/alerts'
export const SEVERITY: Record<Severity, { mark: string; label: string }> = {
  critical: { mark: '✕', label: 'Critical' },
  warning: { mark: '!', label: 'Warning' },
  info: { mark: 'i', label: 'Info' },
}

export async function fetchAlertKinds(): Promise<AlertKind[]> {
  return (await apiFetch<{ data: AlertKind[] }>(`${BASE}/kinds`)).data
}
export function fetchAlertRules(): Promise<AlertRules> {
  return apiFetch<AlertRules>(`${BASE}/rules`)
}
export function createAlertRule(body: AlertRuleBody): Promise<unknown> {
  return apiFetch(`${BASE}/rules`, { method: 'POST', body })
}
export function updateAlertRule(id: string, body: Partial<AlertRuleBody>): Promise<unknown> {
  return apiFetch(`${BASE}/rules/${id}`, { method: 'PATCH', body })
}
export function deleteAlertRule(id: string): Promise<unknown> {
  return apiFetch(`${BASE}/rules/${id}`, { method: 'DELETE' })
}
export function fetchIncidents(
  state: IncidentState | '',
  severity: Severity | '',
  page: number,
): Promise<{ data: Incident[]; meta: { total: number; page: number; limit: number } }> {
  const query = new URLSearchParams({ page: String(page) })
  if (state) query.set('state', state)
  if (severity) query.set('severity', severity)
  return apiFetch(`${BASE}/incidents?${query}`)
}
export async function fetchIncident(id: string): Promise<IncidentDetail> {
  return (await apiFetch<{ data: IncidentDetail }>(`${BASE}/incidents/${encodeURIComponent(id)}`)).data
}
export function acknowledgeIncident(id: number): Promise<unknown> {
  return apiFetch(`${BASE}/incidents/${id}/acknowledge`, { method: 'POST' })
}
export function addIncidentNote(id: number, text: string): Promise<unknown> {
  return apiFetch(`${BASE}/incidents/${id}/notes`, { method: 'POST', body: { text } })
}
export async function fetchSilences(): Promise<Silence[]> {
  return (await apiFetch<{ data: Silence[] }>(`${BASE}/silences`)).data
}
export function createSilence(body: {
  rule_id: string | null
  subject: string | null
  until: string
  reason: string
}): Promise<unknown> {
  return apiFetch(`${BASE}/silences`, { method: 'POST', body })
}
export function endSilence(id: string): Promise<unknown> {
  return apiFetch(`${BASE}/silences/${id}`, { method: 'DELETE' })
}
export async function fetchAlertSummary(): Promise<AlertSummary> {
  return (await apiFetch<{ data: AlertSummary }>(`${BASE}/summary`)).data
}

/** For example "2 h 5 min". */
export function lasted(from: string, to: string | null): string {
  const minutes = Math.max(0, Math.floor((new Date(to ?? Date.now()).getTime() - new Date(from).getTime()) / 60_000))
  if (minutes < 1) return 'less than a minute'
  if (minutes < 60) return `${minutes} min`
  if (minutes < 1440) return `${Math.floor(minutes / 60)} h ${minutes % 60} min`
  return `${Math.floor(minutes / 1440)} d ${Math.floor(minutes / 60) % 24} h`
}
