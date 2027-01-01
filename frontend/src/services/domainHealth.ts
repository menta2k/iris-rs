import { apiFetch } from './http'

export type HealthStatus = 'ok' | 'warning' | 'failing' | 'unknown'

export interface DnsRecord {
  name: string
  value: string
}

export interface DomainCheck {
  check: string
  status: HealthStatus
  detail: string
  advice: string
  /** To publish, if something is wrong. */
  expected: DnsRecord | null
  last_known: HealthStatus | null
}

export interface Rotation {
  state: 'pending' | 'switched' | 'retired'
  selector: string
  old_selector: string | null
  created_at: string
  switched_at: string | null
  removable_at: string | null
  /** Of the new key, while it waits. */
  record: DnsRecord | null
  old_record_name: string | null
}

export interface DomainHealth {
  id: string
  domain: string
  selector: string
  status: HealthStatus
  results: DomainCheck[]
  checked_at: string | null
  changed_at: string | null
  rotation: Rotation | null
}

export interface DomainChange {
  at: string
  from_status: HealthStatus
  to_status: HealthStatus
  detail: string
}

const domain = (name: string): string => `/domains/${encodeURIComponent(name)}`
const rotation = (id: string): string => `/dkim-domains/${id}/rotation`

export async function fetchDomainHealth(): Promise<DomainHealth[]> {
  return (await apiFetch<{ data: DomainHealth[] }>('/domains/health')).data
}
export function checkDomain(name: string): Promise<unknown> {
  return apiFetch(`${domain(name)}/check`, { method: 'POST' })
}
export async function fetchDomainChanges(name: string, signal?: AbortSignal): Promise<DomainChange[]> {
  return (await apiFetch<{ data: DomainChange[] }>(`${domain(name)}/health/changes`, { signal })).data
}
/** With `privateKey` that key is imported, otherwise one is generated. */
export function startRotation(id: string, selector: string, privateKey = ''): Promise<unknown> {
  const body = { ...(selector && { selector }), ...(privateKey && { private_key: privateKey }) }
  return apiFetch(rotation(id), { method: 'POST', body })
}
export function switchRotation(id: string): Promise<unknown> {
  return apiFetch(`${rotation(id)}/switch`, { method: 'POST' })
}
export function endRotation(id: string): Promise<unknown> {
  return apiFetch(rotation(id), { method: 'DELETE' })
}
