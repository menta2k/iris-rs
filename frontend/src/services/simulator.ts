// What a policy would do with a message, and saved tests of it (spec 019).

import { apiFetch } from './http'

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

export interface RunResult {
  target: Target
  /** Both null if nothing was applied yet. */
  revision: string | null
  result: Simulation | null
}

export interface RunReply {
  results: RunResult[]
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
): Promise<RunReply> => {
  const body = { message, targets, ...(node ? { node } : {}) }
  return (await apiFetch<{ data: RunReply }>('/simulator/run', { method: 'POST', body })).data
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
    s.proxy && `through proxy ${s.proxy}`,
    ...s.limits.map((l) => l.replaceAll('_', ' ')),
  ]
  return parts.filter(Boolean).join(', ')
}

/** `0.3333` as "33%", and very small shares as "<1%". */
export function sharePercent(share: number): string {
  if (share > 0 && share < 0.01) return '<1%'
  return `${Math.round(share * 100)}%`
}
