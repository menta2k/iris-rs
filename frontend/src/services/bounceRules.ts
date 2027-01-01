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
  effective?: {
    action: 'suppress' | 'count' | 'none' | 'policy'
    threshold: number | null
    ttl_secs: number | null
    policy: { threshold: number; period_secs: number | null; durations: number[] } | null
    legacy_reason?: string | null
  }
}

export interface BouncePreview {
  sampled: number
  changed: number
  unchanged: number
  cause_changed: number
  action_changed: number
}

export async function previewBounceRule(rule: BounceRuleBody, days: number, id?: string, signal?: AbortSignal) {
  return (await apiFetch<{ data: BouncePreview }>('/bounce-rules/preview', {
    method: 'POST', body: { rule, days, id }, signal,
  })).data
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
export async function testBounceRules(response: string, signal?: AbortSignal): Promise<RuleTest> {
  return (await apiFetch<{ data: RuleTest }>(`${BASE}/test`, { method: 'POST', body: { response }, signal })).data
}
