// Authentication store (US1): login + MFA step-up, current user, permission
// checks used to gate UI. Server-side RBAC is authoritative; this only decides
// what to show.

import { defineStore } from 'pinia'
import { apiFetch, cancelRequests } from '../services/http'
import { clearToken, getToken, setToken } from '../services/token'

export interface CurrentUser {
  id: string
  email: string
  roles: string[]
  permissions: string[]
}

interface LoginReply {
  token: string | null
  mfa_required: boolean
  mfa_token: string | null
}

export type LoginOutcome =
  | { kind: 'complete' }
  | { kind: 'mfa_required'; mfaToken: string }

interface AuthState {
  token: string | null
  user: CurrentUser | null
}

export const useAuthStore = defineStore('auth', {
  state: (): AuthState => ({
    token: getToken(),
    user: null,
  }),

  getters: {
    isAuthenticated: (state): boolean => state.token !== null,
    /** Whether the user holds a permission (owner wildcard `*` grants all). */
    can:
      (state) =>
      (permission: string): boolean => {
        const perms = state.user?.permissions ?? []
        return perms.includes('*') || perms.includes(permission)
      },
  },

  actions: {
    async login(email: string, password: string): Promise<LoginOutcome> {
      const reply = await apiFetch<LoginReply>('/auth/login', {
        method: 'POST',
        body: { email, password },
      })
      if (reply.mfa_required && reply.mfa_token) {
        return { kind: 'mfa_required', mfaToken: reply.mfa_token }
      }
      if (!reply.token) {
        throw new Error('login returned no token')
      }
      await this.completeLogin(reply.token)
      return { kind: 'complete' }
    },

    async verifyMfa(mfaToken: string, code: string): Promise<void> {
      const reply = await apiFetch<LoginReply>('/auth/mfa/verify', {
        method: 'POST',
        body: { mfa_token: mfaToken, code },
        token: null, // the mfa_token is passed in the body, not as the session
      })
      if (!reply.token) {
        throw new Error('MFA verify returned no token')
      }
      await this.completeLogin(reply.token)
    },

    async completeLogin(token: string): Promise<void> {
      setToken(token)
      this.token = token
      await this.fetchMe()
    },

    async fetchMe(): Promise<void> {
      this.user = await apiFetch<CurrentUser>('/auth/me')
    },

    logout(): void {
      const token = this.token
      cancelRequests()
      clearToken()
      this.token = null
      this.user = null
      if (token) void apiFetch('/auth/logout', { method: 'POST', token }).catch(() => undefined)
    },
  },
})
