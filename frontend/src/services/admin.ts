// US1 admin API calls: users, roles, audit, MFA enrollment.

import { apiFetch } from './http'

export interface User {
  id: string
  email: string
  enabled: boolean
  mfa_enrolled: boolean
  mfa_confirmed: boolean
  roles: string[]
}

export interface Role {
  id: string
  name: string
  description: string | null
  builtin: boolean
  permissions: string[]
}

export interface AuditEntry {
  id: string
  occurred_at: string
  actor_email: string | null
  action: string
  target_type: string | null
  target_id: string | null
  success: boolean
  detail: Record<string, unknown>
}

import { listPage, type ListParams } from './paging'

export const listUsers = (params: ListParams) => listPage<User>('/users', params)

export interface CreateUserInput {
  email: string
  password: string
  roles: string[]
  enabled?: boolean
}

export async function createUser(input: CreateUserInput): Promise<User> {
  const reply = await apiFetch<{ data: User }>('/users', { method: 'POST', body: input })
  return reply.data
}

export async function updateUser(
  id: string,
  change: { enabled?: boolean; roles?: string[] },
): Promise<User> {
  const reply = await apiFetch<{ data: User }>(`/users/${id}`, { method: 'PATCH', body: change })
  return reply.data
}

export async function listRoles(): Promise<Role[]> {
  const reply = await apiFetch<{ data: Role[] }>('/roles')
  return reply.data
}

export const listAudit = (params: ListParams) => listPage<AuditEntry>('/audit', params)

export interface MfaEnrollment {
  secret: string
  otpauth_uri: string
}

export async function mfaEnroll(): Promise<MfaEnrollment> {
  const reply = await apiFetch<{ data: MfaEnrollment }>('/auth/mfa/enroll', { method: 'POST' })
  return reply.data
}

export async function mfaConfirm(code: string): Promise<void> {
  await apiFetch('/auth/mfa/confirm', { method: 'POST', body: { code } })
}

export async function mfaDisable(code: string): Promise<void> {
  await apiFetch('/auth/mfa/disable', { method: 'POST', body: { code } })
}

export function changePassword(new_password: string, current_password: string) {
  return apiFetch('/auth/password', { method: 'POST', body: { current_password, new_password } })
}

export function resetPassword(id: string, new_password: string) {
  return apiFetch(`/users/${id}/password`, { method: 'POST', body: { new_password } })
}

export function rotatePassword(path: string, id: string, password: string) {
  return apiFetch<void>(`${path}/${id}/password`, { method: 'PUT', body: { password } })
}

export function setInjectionEnabled(id: string, enabled: boolean) {
  return apiFetch(`/injection-credentials/${id}/enabled`, { method: 'PUT', body: { enabled } })
}
