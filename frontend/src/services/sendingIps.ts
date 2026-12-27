// Sending addresses and their warm-up (spec 016).

import type { Period, RateRow } from './analytics'
import { apiFetch } from './http'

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
export function updateWarmup(id: string, body: WarmupBody): Promise<unknown> {
  return apiFetch(`${BASE}/${id}`, { method: 'PATCH', body })
}
export function deleteWarmup(id: string): Promise<unknown> {
  return apiFetch(`${BASE}/${id}`, { method: 'DELETE' })
}
/** What the operator should know, if anything. */
export async function moveWarmup(id: string, to: 'start' | 'pause' | 'resume'): Promise<string[]> {
  const reply = await apiFetch<{ warnings?: { message: string }[] }>(`${BASE}/${id}/${to}`, { method: 'POST' })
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
