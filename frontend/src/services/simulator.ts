// What a policy would do with a message, and saved tests of it (spec 019).

import { apiFetch } from './http'
import { sourceId } from './sendingIps'

export type Decision = 'accepted' | 'refused' | 'unknown'
export type SpamResult = 'clean' | 'suspicious' | 'spam'
/** Active, saved but not applied, or a version. */
export type Target = 'active' | 'pending' | number

export const DECISION: Record<Decision, [string, string]> = {
  accepted: ['Accepted', 'badge-ok'],
  refused: ['Refused', 'badge-bad'],
  unknown: ['Not known', 'badge-warn'],
}

export interface Header {
  name: string
  value: string
}

export interface SimulatedMessage {
  /** Empty for a bounce. */
  sender: string
  recipient: string
  headers: Header[]
  client_ip: string | null
  /** `address:port` */
  listener: string | null
  login: string | null
  spam_result: SpamResult
}

export interface Source {
  vmta_id?: string
  name: string
  ip: string | null
  /** Between 0 and 1. */
  share: number
  proxy: string | null
  tls: string | null
  ehlo: string | null
  limits: string[]
}

export interface Simulation {
  decision: Decision
  code: number | null
  text: string | null
  listener: string | null
  route: string | null
  destination: string | null
  queue: string | null
  pool: string | null
  sources: Source[]
  signatures: { domain: string; selector: string }[]
  sender_after: string | null
  headers_added: Header[]
  steps: { event: string; text: string }[]
  unknown: string[]
}

export interface DeliveryEvidence {
  route_origin: 'rule' | 'default' | 'server_default' | 'inbound' | 'unknown'
  rule_id: string | null
  rule_name: string | null
  missing_headers: string[]
  source_selection: 'possible' | 'excluded' | 'unavailable' | 'unknown' | null
  version: number | null
  node: string | null
  shaping: boolean
  limits_origin: 'policy'
}

export interface RunResult {
  target: Target
  /** Both null if nothing was applied yet. */
  revision: string | null
  result: Simulation | null
  evidence?: DeliveryEvidence | null
}

export interface RunReply {
  results: RunResult[]
  observations?: { suppressed_now?: boolean | null }
  /** Names of the fields that differ between the first two. */
  differences: string[]
}

export interface Expected {
  decision: Decision
  /** What is missing is not compared. */
  pool?: string
  route?: string
}

export interface NewPolicyTest {
  name: string
  message: SimulatedMessage
  expected: Expected
}

export interface PolicyTest extends NewPolicyTest {
  id: string
  created_by: string
  updated_at: string
}

export interface TestOutcome {
  id: string
  name: string
  passed: boolean
  expected: Expected
  /** Null if there was no time left. */
  actual: { decision: Decision; pool: string | null; route: string | null; text: string | null } | null
}

export interface TestRun {
  data: TestOutcome[]
  /** Null if nothing was applied yet. */
  revision: string | null
  suppressions_checked: boolean
}

const TESTS = '/simulator/tests'

export const simulate = async (
  message: SimulatedMessage,
  targets: Target[],
  node?: string,
  inspection?: { sourceId?: string; signal?: AbortSignal },
): Promise<RunReply> => {
  const body = {
    message, targets, ...(node ? { node } : {}),
    ...(inspection ? { inspect: true, ...(inspection.sourceId ? { source_id: inspection.sourceId } : {}) } : {}),
  }
  return (await apiFetch<{ data: RunReply }>('/simulator/run', { method: 'POST', body, signal: inspection?.signal })).data
}

export const fetchTests = async (): Promise<PolicyTest[]> =>
  (await apiFetch<{ data: PolicyTest[] }>(TESTS)).data

/** Replaces the test `id`, or makes a new one. */
export const saveTest = async (test: NewPolicyTest, id?: string): Promise<PolicyTest> => {
  const [path, method] = id ? [`${TESTS}/${id}`, 'PUT' as const] : [TESTS, 'POST' as const]
  return (await apiFetch<{ data: PolicyTest }>(path, { method, body: test })).data
}

export const deleteTest = (id: string): Promise<void> => apiFetch(`${TESTS}/${id}`, { method: 'DELETE' })

export const runTests = (target: Target): Promise<TestRun> =>
  apiFetch(`${TESTS}/run`, { method: 'POST', body: { target } })

export function targetName(target: Target): string {
  if (target === 'active') return 'Active'
  return target === 'pending' ? 'Not applied yet' : `v${target}`
}

/** From lines like `Subject: Hello`. Null if a line is not one. */
export function parseHeaders(text: string): Header[] | null {
  const lines = text.split('\n').filter((line) => line.trim())
  const headers = lines.map((line) => {
    const colon = line.indexOf(':')
    return { name: line.slice(0, colon).trim(), value: line.slice(colon + 1).trim(), ok: colon > 0 }
  })
  if (headers.some((h) => !h.ok || !h.name)) return null
  return headers.map(({ name, value }) => ({ name, value }))
}

export const headerLines = (headers: Header[]): string =>
  headers.map((h) => `${h.name}: ${h.value}`).join('\n')

/** "Accepted, group bulk" */
export function outcomeText(o: Expected | NonNullable<TestOutcome['actual']>): string {
  const parts = [DECISION[o.decision][0]]
  if (o.pool) parts.push(`group ${o.pool}`)
  if (o.route) parts.push(`route ${o.route}`)
  return parts.join(', ')
}

const TLS: Record<string, string> = {
  Disabled: 'no encryption',
  Opportunistic: 'encrypted if offered',
  OpportunisticInsecure: 'encrypted if offered, certificate not checked',
  Required: 'encryption required',
  RequiredInsecure: 'encryption required, certificate not checked',
}

/** What is known about a sending address besides its name and share. */
export function sourceDetails(s: Source): string {
  const parts = [
    s.tls && (TLS[s.tls] ?? s.tls),
    s.ehlo && `says ${s.ehlo}`,
    s.proxy && (s.proxy === 'Configured proxy' ? 'via configured proxy' : `through proxy ${s.proxy}`),
    ...s.limits.map((l) => l.replaceAll('_', ' ')),
  ]
  return parts.filter(Boolean).join(', ')
}

/** `0.3333` as "33%", and very small shares as "<1%". */
export function sharePercent(share: number): string {
  if (share > 0 && share < 0.01) return '<1%'
  return `${Math.round(share * 100)}%`
}

export const parseLookupSource = sourceId

export function parseLookupTarget(value: unknown): Target | null {
  if (value === 'active' || value === 'pending') return value
  if (typeof value !== 'string' || !/^[1-9]\d*$/.test(value)) return null
  const version = Number(value)
  return Number.isSafeInteger(version) ? version : null
}

interface SourceChange {
  name: string
  field: string
  before: string
  after: string
}
const comparisonShare = new Intl.NumberFormat('en', { style: 'percent', maximumFractionDigits: 6 })
const sourceKey = (source: Source) => source.vmta_id ?? source.name

export function compareSources(before: Source[], after: Source[]): SourceChange[] {
  const previous = new Map(before.map(source => [sourceKey(source), source]))
  const next = new Map(after.map(source => [sourceKey(source), source]))
  const changes: SourceChange[] = []
  for (const key of new Set([...previous.keys(), ...next.keys()])) {
    const a = previous.get(key)
    const b = next.get(key)
    const name = (b ?? a)!.name
    if (!a || !b) {
      changes.push({ name, field: 'Candidate', before: a ? 'Possible' : 'Unavailable', after: b ? 'Possible' : 'Unavailable' })
      continue
    }
    const items: [string, string | null, string | null][] = [
      ['Name', a.name, b.name],
      ['TLS', a.tls, b.tls],
      ['Address', a.ip, b.ip],
      ['Share', comparisonShare.format(a.share), comparisonShare.format(b.share)],
      ['EHLO', a.ehlo, b.ehlo],
      ['Proxy', a.proxy, b.proxy],
      ['Policy limits', [...a.limits].sort().join(', '), [...b.limits].sort().join(', ')],
    ]
    for (const [field, oldValue, newValue] of items) {
      if (oldValue !== newValue) changes.push({ name, field, before: oldValue || 'Unknown', after: newValue || 'Unknown' })
    }
  }
  return changes
}
