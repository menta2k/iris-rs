import { apiFetch } from './http'

export type MoveState = 'running' | 'done' | 'incomplete' | 'failed'

export interface MoveTarget {
  name: string
  kind: 'group' | 'vmta'
  usable: boolean
  why_not: string | null
}

export interface MoveOptions {
  source: string
  /** The provider of the queue's domain, if all its queues can be moved at once. */
  provider: { key: string; name: string } | null
  /** The group that all of these queues use, if it is one. */
  group: string | null
  queues: { queue: string; group: string | null; messages: number; movable: boolean; why_not: string | null }[]
  /** Of the queues that can be moved. */
  messages: number
  targets: MoveTarget[]
  /** Why nothing can be moved now. */
  blocked: string | null
}

export interface MovedQueue {
  queue: string
  found: number
  arrived: number
  unaccounted: number
  nodes: { node: string; state: 'running' | 'done' | 'failed' | 'expired'; result: string; found: number }[]
}

export interface QueueMove {
  id: string
  source: string
  target: string
  reason: string
  created_by: string
  created_at: string
  finished_at: string | null
  state: MoveState
  summary: string
  found: number
  arrived: number
  unaccounted: number
  queues: MovedQueue[]
}

export type MoveSource = { queue: string } | { provider: string }

export async function fetchMoveOptions(source: MoveSource): Promise<MoveOptions> {
  const reply = await apiFetch<{ data: MoveOptions }>(`/queues/move/options?${new URLSearchParams(source)}`)
  return reply.data
}

export async function moveWaitingMail(body: MoveSource & { target: string; reason?: string }): Promise<QueueMove> {
  const reply = await apiFetch<{ data: QueueMove }>('/queues/move', { method: 'POST', body })
  return reply.data
}

export async function fetchMoves(): Promise<QueueMove[]> {
  const reply = await apiFetch<{ data: QueueMove[] }>('/queues/moves')
  return reply.data
}

export const MOVE_STATES: Record<MoveState, string> = {
  running: 'Running',
  done: 'Done',
  incomplete: 'Check needed',
  failed: 'Nothing moved',
}

/** `Yahoo and AOL` for `provider:yahoo` is not known here, so the key is shown. */
export function sourceLabel(source: string): string {
  return source.startsWith('provider:') ? `All queues of ${source.slice(9)}` : source
}

const NOTE = /iris-move:[0-9a-f-]{36} from (.+?) to ([^:]+)(?:: (.*))?$/

/** What KumoMTA noted with a moved message, in words. Null for other notes. */
export function moveNote(response: string | null | undefined): string | null {
  const found = NOTE.exec(response ?? '')
  if (!found) return null
  const [, from, to, reason] = found
  return `Moved from ${from} to ${to}${reason ? `: ${reason}` : ''}`
}
