// API keys (spec 025): the own ones, and those of a user for who manages users.
import { apiFetch } from './http'

export interface ApiKey {
  id: string
  name: string
  hint: string
  created_at: string
  expires_at: string | null
  last_used_at: string | null
  expired: boolean
}

const path = (user?: string) => (user ? `/users/${user}/api-keys` : '/auth/api-keys')

export const listApiKeys = async (user?: string) =>
  (await apiFetch<{ data: ApiKey[] }>(path(user))).data

export const revokeApiKey = (id: string, user?: string) =>
  apiFetch<void>(`${path(user)}/${id}`, { method: 'DELETE' })

/** The value of the key is only in this answer. */
export const createApiKey = async (name: string, days: number | null) =>
  (await apiFetch<{ data: ApiKey & { key: string } }>(path(), {
    method: 'POST',
    body: days ? { name, expires_in_days: days } : { name },
  })).data
