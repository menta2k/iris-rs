// Versions of the applied configuration (spec 011).

import { apiFetch } from './http'

export type ChangeKind = 'added' | 'removed' | 'changed'

export interface FieldChange {
  field: string
  old: unknown
  new: unknown
}

export interface Difference {
  entity: string
  name: string
  change: ChangeKind
  fields: FieldChange[]
  restorable: boolean
}

export interface NodeEffect {
  node_id: string
  changed: boolean
  restart_required: boolean
}

export interface ConfigVersion {
  version: number
  created_at: string
  author: string
  note: string | null
  summary: Record<string, Partial<Record<ChangeKind, number>>>
  restored_from: number | null
  active: boolean
}

export interface VersionDetails extends ConfigVersion {
  content: string
  /** Only for the active version of a cluster. */
  nodes?: { node_id: string; adopted: boolean }[]
}

export interface Comparison {
  changes: Difference[]
  policy_diff: string
  notes: string[]
}

export interface EntryRef {
  entity: string
  name: string
}

export interface RestorePlan {
  from_version: number
  base_revision: string
  changes: Difference[]
  disabled: EntryRef[]
  removed: EntryRef[]
  obstacles: { code: string; message: string }[]
  not_restorable: Difference[]
}

/** A version, or what is saved but not applied. */
export type Side = number | 'pending'

const VERSIONS = '/kumo-config/versions'

export const listVersions = (
  page: number,
  pageSize: number,
): Promise<{ data: ConfigVersion[]; meta: { total: number } }> =>
  apiFetch(`${VERSIONS}?page=${page}&page_size=${pageSize}`)

export const getVersion = async (version: number): Promise<VersionDetails> =>
  (await apiFetch<{ data: VersionDetails }>(`${VERSIONS}/${version}`)).data

export const compareVersions = async (from: Side, to: Side): Promise<Comparison> =>
  (await apiFetch<{ data: Comparison }>(`/kumo-config/diff?from=${from}&to=${to}`)).data

export const restorePlan = async (version: number): Promise<RestorePlan> =>
  (await apiFetch<{ data: RestorePlan }>(`${VERSIONS}/${version}/restore-plan`)).data

export async function restoreVersion(version: number, baseRevision: string): Promise<void> {
  const body = { base_revision: baseRevision }
  await apiFetch(`${VERSIONS}/${version}/restore`, { method: 'POST', body })
}

const ENTITIES: Record<string, [string, string]> = {
  listener: ['Listener', 'listeners'],
  vmta: ['VMTA', 'VMTAs'],
  vmta_group: ['VMTA group', 'VMTA groups'],
  warmup: ['warm-up', 'warm-ups'],
  routing_rule: ['Routing rule', 'routing rules'],
  dkim: ['DKIM domain', 'DKIM domains'],
  tls_policy: ['TLS policy', 'TLS policies'],
  inbound_route: ['Inbound route', 'inbound routes'],
  smtp_auth_user: ['SMTP user', 'SMTP users'],
  global: ['Configuration file', 'settings from the configuration file'],
}

export const entityName = (entity: string): string => ENTITIES[entity]?.[0] ?? entity

/** "2 VMTAs added, 1 listener changed" */
export function summaryText(summary: ConfigVersion['summary']): string {
  const parts = Object.entries(summary).flatMap(([entity, counts]) =>
    Object.entries(counts).map(([change, count]) => {
      const [one, many] = ENTITIES[entity] ?? [entity, entity]
      if (entity === 'global') return `${many} changed`
      const singular = /^[A-Z]{2}/.test(one) ? one : one.toLowerCase()
      return `${count} ${count === 1 ? singular : many} ${change}`
    }),
  )
  return parts.join(', ')
}
