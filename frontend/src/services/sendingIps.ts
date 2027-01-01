// Sending addresses and their warm-up (spec 016).

import type { Period, RateRow } from './analytics'
import { apiFetch } from './http'
import { listResource } from './outbound'

export type WarmupStatus = 'draft' | 'active' | 'paused' | 'completed'
export const WARMUP_STATUS: Record<WarmupStatus, [string, string]> = {
  draft: ['Draft', 'badge-off'],
  active: ['Active', 'badge-ok'],
  paused: ['Paused', 'badge-warn'],
  completed: ['Completed', 'badge-off'],
}

/** From 0 to 1. */
export interface RateLimits {
  max_bounce_rate: number
  max_deferral_rate: number
  max_complaint_rate: number
}

export interface WarmupBody extends RateLimits {
  vmta_id: string
  /** Messages of each day. */
  plan: number[]
  auto_resume: boolean
}

export interface Warmup extends RateLimits {
  id: string
  updated_at: string
  /** Null: made by an earlier version for an address that no VMTA has. */
  vmta_id: string | null
  vmta_name: string | null
  ip: string | null
  plan: number[]
  auto_resume: boolean
  status: WarmupStatus
  /** Counts from 0. */
  stage: number
  /** Null until the limit is applied. */
  stage_since: string | null
  daily_limit: number | null
  pause_reason: string | null
  paused_by_iris: boolean
  applied: boolean
  /** What a running one waits for: Apply, its VMTA is off, or traffic shaping is on. */
  waits_for: 'apply' | 'vmta' | 'shaping' | null
}

export interface WarmupStats {
  id: string
  sent_today: number | null
}

export interface WarmupEvent {
  daily_limit: number | null
  at: string
  kind: string
  stage: number
  detail: string
  /** Null: Iris. */
  actor: string | null
}
const EVENTS: Record<string, string> = {
  created: 'Created',
  changed: 'Changed',
  started: 'Started',
  next_day: 'Next day began',
  paused: 'Paused',
  resumed: 'Resumed',
  completed: 'Completed',
}
export const eventName = (kind: string): string => EVENTS[kind] ?? kind.replaceAll('_', ' ')

export type IpState = 'good' | 'watch' | 'bad' | 'unknown'
export const IP_STATE: Record<IpState, [string, string]> = {
  good: ['Good', 'badge-ok'],
  watch: ['Watch', 'badge-warn'],
  bad: ['Bad', 'badge-bad'],
  unknown: ['Not known', 'badge-off'],
}

export interface SendingIp {
  vmta_id: string
  name: string
  ip: string
  ehlo_domain: string
  enabled: boolean
  state: IpState
  reasons: string[]
  limits: RateLimits
  /** The last 24 hours. */
  day: RateRow
  /** False: no blocklist is configured, or the address is not public. */
  lists_asked: boolean
  /** Null: not checked yet. */
  listed_on: { zone: string; since: string; detail: string }[] | null
  unknown_lists: string[] | null
  reverse_dns: { status: 'ok' | 'wrong' | 'unknown'; name: string | null; detail: string } | null
  checked_at: string | null
  warmup: {
    id: string
    status: WarmupStatus
    stage: number
    days: number
    daily_limit: number | null
    pause_reason: string | null
  } | null
}
export interface SendingIpDetails extends SendingIp {
  providers: RateRow[]
  deferrals_since: string | null
  events: WarmupEvent[]
}

const BASE = '/warmup-schedules'
type Data<T> = { data: T }

export async function fetchWarmups(): Promise<Warmup[]> {
  return (await apiFetch<Data<Warmup[]>>(BASE)).data
}
export async function fetchWarmupStats(): Promise<WarmupStats[]> {
  return (await apiFetch<Data<WarmupStats[]>>('/warmup/stats')).data
}
export function createWarmup(body: WarmupBody): Promise<unknown> {
  return apiFetch(BASE, { method: 'POST', body })
}
type WarmupRevision = Pick<Warmup, 'id' | 'vmta_id' | 'updated_at'>
export type WarmupAction = 'start' | 'pause' | 'resume'

function mutationPath(schedule: WarmupRevision, action?: WarmupAction): string {
  const expected = new URLSearchParams({ expected_updated_at: schedule.updated_at })
  if (schedule.vmta_id) expected.set('expected_vmta_id', schedule.vmta_id)
  return `${BASE}/${encodeURIComponent(schedule.id)}${action ? '/' + action : ''}?${expected}`
}

export function updateWarmup(schedule: WarmupRevision, body: WarmupBody): Promise<unknown> {
  return apiFetch(mutationPath(schedule), { method: 'PATCH', body })
}
export function deleteWarmup(schedule: WarmupRevision): Promise<unknown> {
  return apiFetch(mutationPath(schedule), { method: 'DELETE' })
}
/** What the operator should know, if anything. */
export async function moveWarmup(schedule: WarmupRevision, to: WarmupAction): Promise<string[]> {
  const reply = await apiFetch<{ warnings?: { message: string }[] }>(mutationPath(schedule, to), { method: 'POST' })
  return (reply.warnings ?? []).map((w) => w.message)
}
export async function fetchWarmupEvents(id: string): Promise<WarmupEvent[]> {
  return (await apiFetch<Data<WarmupEvent[]>>(`${BASE}/${id}/events`)).data
}
export async function proposePlan(target: number, days: number): Promise<number[]> {
  const reply = await apiFetch<Data<{ plan: number[] }>>(`${BASE}/plan`, { method: 'POST', body: { target, days } })
  return reply.data.plan
}

export async function fetchSendingIps(): Promise<SendingIp[]> {
  return (await apiFetch<Data<SendingIp[]>>('/sending-ips')).data
}
export async function fetchSendingIp(id: string, period: Period): Promise<SendingIpDetails> {
  return (await apiFetch<Data<SendingIpDetails>>(`/sending-ips/${encodeURIComponent(id)}?period=${period}`)).data
}
export async function checkSendingIp(id: string, period: Period): Promise<SendingIpDetails> {
  const path = `/sending-ips/${encodeURIComponent(id)}/check?period=${period}`
  return (await apiFetch<Data<SendingIpDetails>>(path, { method: 'POST' })).data
}

/** `50, 100 200` → numbers; null if something is not a whole number. */
export function parsePlan(text: string): number[] | null {
  const parts = text.split(/[\s,;]+/).filter(Boolean)
  return parts.every((p) => /^\d+$/.test(p)) ? parts.map(Number) : null
}

export interface SourceGroup {
  id: string
  name: string
  enabled: boolean
  members: { vmta_id: string; vmta_name: string; weight: number }[]
}

interface SourceRule {
  id: string
  name: string
  enabled: boolean
  egress_pool: string
}

interface SourceDefaultRoute {
  kind: 'group' | 'vmta' | null
  egress_pool: string | null
}

type SourceIdentity = Pick<SendingIp, 'vmta_id' | 'name'>
type GroupMembership = Omit<SourceGroup, 'members'> & { members: Pick<SourceGroup['members'][number], 'vmta_id'>[] }

export function sourceId(value: unknown): string | null {
  return typeof value === 'string' && /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i.test(value)
    ? value.toLowerCase() : null
}

export function groupsForSource<T extends GroupMembership>(groups: T[], id: string | null): T[] {
  return id ? groups.filter(group => group.members.some(member => member.vmta_id === id)) : []
}

export function sourceDependencies<T extends GroupMembership>(
  source: SourceIdentity,
  groups: T[] | null,
  rules: SourceRule[] | null,
  route: SourceDefaultRoute | null,
) {
  const memberships = groupsForSource(groups ?? [], sourceId(source.vmta_id))
  const memberNames = new Set(memberships.map(group => group.name))
  const groupNames = new Set(groups?.map(group => group.name))
  return {
    groups: memberships,
    rules: (rules ?? []).filter(rule => memberNames.has(rule.egress_pool) ||
      (groups !== null && rule.egress_pool === source.name && !groupNames.has(rule.egress_pool))),
    defaultRoute: route?.egress_pool && (route.kind === 'group'
      ? memberNames.has(route.egress_pool) : route.kind === 'vmta' && route.egress_pool === source.name)
      ? route.egress_pool : null,
    incomplete: !groups || !rules || !route,
  }
}

export async function fetchSourceDependencies(source: SourceIdentity, routingVisible: boolean) {
  const [groups, rules, route] = await Promise.allSettled([
    listResource<SourceGroup>('/vmta-groups'),
    routingVisible ? listResource<SourceRule>('/routing-rules') : null,
    routingVisible ? apiFetch<Data<SourceDefaultRoute>>('/default-route') : null,
  ])
  return sourceDependencies(
    source,
    groups.status === 'fulfilled' ? groups.value : null,
    rules.status === 'fulfilled' ? rules.value : null,
    route.status === 'fulfilled' ? route.value?.data ?? null : null,
  )
}

export function selectWarmups<T extends Pick<Warmup, 'id' | 'vmta_id'>>(
  list: T[],
  vmta?: unknown,
  schedule?: unknown,
): T[] {
  const assigned = sourceId(vmta)
  const selected = sourceId(schedule)
  if ((vmta !== undefined && !assigned) || (schedule !== undefined && !selected)) return []
  return list.filter(item => (!assigned || item.vmta_id === assigned) && (!selected || item.id === selected))
}

type WarmupSelection = Pick<Warmup, 'id' | 'vmta_id' | 'updated_at' | 'status'>
export function warmupMatches(snapshot: WarmupSelection, current?: WarmupSelection): boolean {
  return Boolean(current && snapshot.updated_at && current.updated_at === snapshot.updated_at &&
    current.id === snapshot.id && current.vmta_id === snapshot.vmta_id && current.status === snapshot.status)
}

export const warmupName = (w: Warmup): string => w.vmta_name ?? w.ip ?? 'No VMTA'
export const runningWarmup = (w: Warmup): boolean => w.status === 'active' || w.status === 'paused'

const WAITS = {
  apply: 'Waits until the configuration is applied',
  vmta: 'No effect while the VMTA is disabled',
  shaping: 'Limits are controlled by traffic shaping',
}

export function warmupProgress(w: Pick<Warmup, 'status' | 'plan' | 'stage' | 'stage_since' | 'applied' | 'waits_for'>): string {
  if (w.status === 'completed') return 'No limit remaining'
  if (!w.plan.length) return 'Needs a plan'
  if (w.status === 'draft') return `${w.plan.length} days`
  if (w.waits_for) return WAITS[w.waits_for]
  const day = w.stage_since ? `Day ${w.stage + 1} of ${w.plan.length}` : `Day ${w.stage + 1} begins within minutes`
  return w.applied ? `Applied · ${day}` : day
}
