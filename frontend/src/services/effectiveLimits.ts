import { apiFetch } from './http'

const units = {
  messages_per_day: 'messages / day',
  messages_per_hour: 'messages / hour',
  messages: 'messages',
  connections: 'connections',
}
type Unit = keyof typeof units
type Mode = 'single' | 'shared' | 'split' | 'unknown'

interface Measure {
  key: string
  unit: Unit
  origin: string
  scope: string
  configured: number | null
  applied: number | null
  reason: string
}

export interface EffectiveLimits {
  vmta_id: string
  node_id: string | null
  observed_at: string
  enabled: boolean
  schedule: 'draft' | 'active' | 'paused' | 'completed' | null
  valkey: 'degraded' | 'unknown'
  limits: Measure[]
  allocation: {
    mode: Mode
    parts: number | null
    participants: number
    adopted: number
    saved_shared: boolean
    published_shared: boolean | null
    nodes: { id: string; maintenance: boolean; adoption: 'current' | 'different' | 'missing'; shared?: boolean | null }[] | null
  }
  usage: { used: number; remaining: number; window_started_at: string } | null
  warnings: string[]
}

export function formatLimit(value: number | null, unit: Unit): string {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 && units[unit]
    ? `${value.toLocaleString(undefined, { maximumFractionDigits: 2 })} ${units[unit]}` : 'Unknown'
}

export function allocationLabel(mode: Mode, parts: number | null): string {
  if (parts === null || !Number.isSafeInteger(parts) || parts <= 0) return 'Allocation unknown'
  if (mode === 'shared' && parts === 1) return 'Shared across nodes'
  if (mode === 'single' && parts === 1) return 'Single node'
  return mode === 'split' ? `Divided into ${parts} ${parts === 1 ? 'part' : 'parts'}` : 'Allocation unknown'
}

export async function fetchEffectiveLimits(id: string, node?: string): Promise<EffectiveLimits> {
  const search = node ? '?' + new URLSearchParams({ node_id: node }) : ''
  const reply = await apiFetch<{ data: EffectiveLimits }>(`/sending-ips/${encodeURIComponent(id)}/limits${search}`)
  if (reply.data?.vmta_id !== id || (reply.data.node_id ?? '') !== (node ?? '') || !Array.isArray(reply.data.limits)) {
    throw new Error('Limits for the selected scope are unavailable.')
  }
  return reply.data
}
