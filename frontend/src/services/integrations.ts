// Whether integrations are real, simulated or off (spec 010).

import { apiFetch } from './http'

export type IntegrationName = 'mailbox' | 'certificates' | 'notifications' | 'event_processors'

export interface Integration {
  name: IntegrationName
  mode: 'live' | 'simulated' | 'disabled'
  /** Why it is not live. */
  reason: string | null
}

export async function getIntegration(name: IntegrationName): Promise<Integration | undefined> {
  const reply = await apiFetch<{ data: Integration[] }>('/integrations')
  return reply.data.find((i) => i.name === name)
}

export interface BlocklistResult {
  zone: string
  result: 'listed' | 'not_listed' | 'unknown'
  detail: string
}

export interface BlocklistReply {
  ip: string
  /** null if no list says listed and at least one gave no answer. */
  listed: boolean | null
  lists: BlocklistResult[]
}

export async function checkBlocklists(ip: string): Promise<BlocklistReply> {
  return (await apiFetch<{ data: BlocklistReply }>('/tools/rbl-check', { method: 'POST', body: { ip } })).data
}
