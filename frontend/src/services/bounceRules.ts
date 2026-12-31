import { apiFetch } from './http'

export type RuleAction = 'suppress' | 'soft' | 'ignore' | 'assign'

export interface BounceRuleBody {
  pattern: string
  note: string
  action: RuleAction
  min_attempts: number
  /** Seconds; null: as in Global settings. */
  suppress_ttl: number | null
  /** For `assign`: the cause the rule gives, such as `mailbox_full`. */
  cause?: string | null
  enabled: boolean
}

export interface BounceRule extends BounceRuleBody {
  id: string
  /** 1 decides first. */
  position: number
}

export interface RuleTest {
  rule: BounceRule | null
  action: 'suppress' | 'count' | 'none'
  explanation: string
  /** What Iris takes the answer for, such as `mailbox_full`. */
  cause: string
  cause_label: string
  /** The own rule that gave the cause; null: Iris recognised it. */
  assigned_by: BounceRule | null
  /** Who decides: the policy of the cause, nobody yet (watched), or the rules as before. */
  outcome: 'policy' | 'watch' | 'as_before'
  summary: string
}

const BASE = '/bounce-rules'

export async function fetchBounceRules(): Promise<BounceRule[]> {
  return (await apiFetch<{ data: BounceRule[] }>(BASE)).data
}
export function createBounceRule(body: BounceRuleBody): Promise<unknown> {
  return apiFetch(BASE, { method: 'POST', body })
}
export function updateBounceRule(id: string, body: Partial<BounceRuleBody>): Promise<unknown> {
  return apiFetch(`${BASE}/${id}`, { method: 'PATCH', body })
}
export function deleteBounceRule(id: string): Promise<unknown> {
  return apiFetch(`${BASE}/${id}`, { method: 'DELETE' })
}
export async function orderBounceRules(ids: string[]): Promise<BounceRule[]> {
  return (await apiFetch<{ data: BounceRule[] }>(`${BASE}/order`, { method: 'PUT', body: { ids } })).data
}
export async function testBounceRules(response: string): Promise<RuleTest> {
  return (await apiFetch<{ data: RuleTest }>(`${BASE}/test`, { method: 'POST', body: { response } })).data
}
