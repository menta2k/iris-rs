import { apiFetch } from './http'

export type StepStatus = 'done' | 'warning' | 'missing' | 'unknown'
export type StepKey =
  | 'domain' | 'dkim' | 'dns' | 'verify' | 'dmarc' | 'bounce_domain'
  | 'group' | 'routing' | 'simulation' | 'test' | 'delivery' | 'activate'

export interface Step {
  step: number
  key: StepKey
  title: string
  status: StepStatus
  /** False: the domain can go live without it. */
  required: boolean
  detail: string
}
export interface Onboarding {
  domain: string
  state: 'in_progress' | 'active' | 'abandoned'
  pool: string | null
  listeners: string[]
  test_recipient: string | null
  /** Of `dmarc` and `bounce_domain`: left out on purpose. */
  skipped: string[]
  /** True: the wizard generated the DKIM key of the domain. */
  created_dkim: boolean
  created_rule: string | null
  started_by: string
  started_at: string
  updated_at: string
}
export interface DnsRecord {
  check: string
  type: string
  name: string
  /** What to publish; null where the published record needs no change. */
  value: string | null
  status: 'ok' | 'warning' | 'failing' | 'unknown'
  detail: string | null
  advice: string | null
}
export interface OnboardingView {
  onboarding: Onboarding
  steps: Step[]
  next_step: StepKey | null
  records: DnsRecord[]
  dkim: { selector: string; enabled: boolean; name: string; value: string } | null
  /** True: the saved configuration is not the applied one. */
  pending_changes: boolean
  /** After Activate: the listeners whose Allowed From list got the domain. */
  listeners?: string[]
}
export interface Choices {
  pool?: string
  listeners?: string[]
  test_recipient?: string
  skipped?: string[]
}
export interface TestFate {
  status: 'delivered' | 'deferred' | 'bounced' | 'expired' | 'accepted' | 'unknown'
  answer: string | null
  source: string | null
  at: string | null
}
export interface OnboardingTest {
  id: string
  recipient: string
  node: string
  sent_by: string
  sent_at: string
  fate: TestFate
}
export interface SimulationResult {
  decision: 'accepted' | 'refused' | 'unknown'
  text: string | null
  pool: string | null
  sources: { name: string; ip: string | null }[]
  signatures: { domain: string; selector: string }[]
  sender_after: string | null
}

const BASE = '/onboardings'
const one = (domain: string): string => `${BASE}/${encodeURIComponent(domain)}`
const data = async <T>(reply: Promise<{ data: T }>): Promise<T> => (await reply).data

export const fetchOnboardings = (): Promise<Onboarding[]> => data(apiFetch(BASE))
export const startOnboarding = (domain: string, selector?: string): Promise<OnboardingView> =>
  data(apiFetch(BASE, { method: 'POST', body: { domain, ...(selector ? { selector } : {}) } }))
export const fetchOnboarding = (domain: string): Promise<OnboardingView> => data(apiFetch(one(domain)))
export const chooseOnboarding = (domain: string, choices: Choices): Promise<OnboardingView> =>
  data(apiFetch(one(domain), { method: 'PATCH', body: choices }))
export const simulateOnboarding = async (domain: string): Promise<SimulationResult | null> =>
  (await data<{ result: SimulationResult | null }>(apiFetch(`${one(domain)}/simulate`, { method: 'POST' }))).result
export const sendOnboardingTest = (domain: string, recipient: string): Promise<unknown> =>
  apiFetch(`${one(domain)}/test`, { method: 'POST', body: recipient ? { recipient } : {} })
export const fetchOnboardingTests = (domain: string): Promise<OnboardingTest[]> =>
  data(apiFetch(`${one(domain)}/tests`))
export const activateOnboarding = (domain: string): Promise<OnboardingView> =>
  data(apiFetch(`${one(domain)}/activate`, { method: 'POST' }))
export const abandonOnboarding = (domain: string, remove: string[]): Promise<unknown> =>
  apiFetch(one(domain), { method: 'DELETE', body: { remove } })

export const STATE_LABELS: Record<Onboarding['state'], string> = {
  in_progress: 'Being set up',
  active: 'Active',
  abandoned: 'Abandoned',
}
export const FATE_LABELS: Record<TestFate['status'], string> = {
  delivered: 'Delivered',
  deferred: 'Deferred, will be tried again',
  bounced: 'Bounced',
  expired: 'Expired',
  accepted: 'On its way',
  unknown: 'Not in the mail log yet',
}
