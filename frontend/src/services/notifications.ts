// Channels that notifications are sent to (spec 010 US4).

import { apiFetch } from './http'

export type Security = 'starttls' | 'tls' | 'none'

export interface EmailConfig {
  smtp_host: string
  smtp_port: number
  security: Security
  username: string
  from: string
}

export interface Channel {
  id: string
  name: string
  kind: 'email' | 'webhook'
  /** The email address or URL. */
  target: string
  config: Partial<EmailConfig>
  enabled: boolean
  has_secret: boolean
}

export interface ChannelInput extends Omit<Channel, 'id' | 'has_secret'> {
  /** Left out: keep the stored one. */
  secret?: string
}

const PATH = '/notification-channels'

export const listChannels = async (): Promise<Channel[]> =>
  (await apiFetch<{ data: Channel[] }>(PATH)).data

/** Creates a channel if there is no `id`. */
export const saveChannel = (body: ChannelInput, id?: string): Promise<unknown> =>
  apiFetch(id ? `${PATH}/${id}` : PATH, { method: id ? 'PUT' : 'POST', body })

export const deleteChannel = (id: string): Promise<void> =>
  apiFetch(`${PATH}/${id}`, { method: 'DELETE' })

export const testChannel = async (
  id: string,
): Promise<{ answer?: string; simulated?: boolean }> =>
  (
    await apiFetch<{ data: { answer?: string; simulated?: boolean } }>(`${PATH}/${id}/test`, {
      method: 'POST',
    })
  ).data
