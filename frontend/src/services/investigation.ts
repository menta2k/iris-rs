// One message from its submission to its last attempt (spec 041).

import { apiFetch } from './http'

export interface Named {
  name: string
  /** Whether the configuration of now has something of this name. */
  exists: boolean
}

export interface Attempt {
  number: number
  at: string
  peer: string | null
  vmta: string | null
  source_address: string | null
  code: number | null
  response: string | null
  cause: string | null
  result: 'deferred' | 'delivered' | 'failed'
}

export interface Investigation {
  message: {
    id: string
    recipient: string | null
    sender: string | null
    state: 'delivered' | 'failed' | 'waiting'
    finished: boolean
  }
  /** `facts`: noted for this message. `facts_now`: noted for new mail. */
  recording: { facts: boolean; facts_now: boolean }
  submission: {
    recorded: boolean
    via: string | null
    by: string | null
    client_address: string | null
    at: string | null
  }
  routing: {
    rule: Named | null
    /** True: no rule matched. False without a rule: not recorded. */
    no_rule: boolean
    group: Named | null
    /** True: routing chose none. False without a group: not recorded. */
    no_group: boolean
    vmta: Named | null
    source_address: string | null
    node: string | null
    provider: string | null
    config_version: { number: number; kept: boolean; current: boolean } | null
  }
  authentication: {
    /** Null: not recorded. */
    dkim: { signed: boolean; domain: string | null; selector: string | null; exists: boolean } | null
    return_address: string | null
  }
  delivery: {
    /** False: some attempts were not recorded. */
    complete: boolean
    attempt_count: number
    next_attempt: string | null
    attempts: Attempt[]
    steps: { at: string; record_type: string; node: string | null; response: string | null }[]
    result: {
      record_type: string
      at: string
      response: string | null
      code: number | null
      cause: string | null
    } | null
  }
}

export interface FilterValues {
  vmtas: string[]
  groups: string[]
  providers: string[]
  nodes: string[]
  config_versions: number[]
  /** The oldest message whose facts were noted. Null: none yet. */
  facts_since: string | null
}

export async function getInvestigation(messageId: string): Promise<Investigation> {
  const reply = await apiFetch<{ data: Investigation }>(
    `/messages/${encodeURIComponent(messageId)}/investigation`,
  )
  return reply.data
}

export async function getFilterValues(): Promise<FilterValues> {
  return (await apiFetch<{ data: FilterValues }>('/messages/filters')).data
}

/** Where the page of a message is. */
export const investigationPath = (messageId: string): string =>
  `/operations/messages/${encodeURIComponent(messageId)}`

export const STATE_NAMES: Record<Investigation['message']['state'], string> = {
  delivered: 'Delivered',
  failed: 'Failed',
  waiting: 'Waiting',
}

export const RESULT_NAMES: Record<Attempt['result'], string> = {
  deferred: 'Temporary refusal',
  delivered: 'Delivered',
  failed: 'Refused',
}
