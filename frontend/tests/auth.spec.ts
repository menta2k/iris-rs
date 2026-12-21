import { beforeEach, describe, expect, it, vi } from 'vitest'
import { setActivePinia, createPinia } from 'pinia'
import { useAuthStore } from '../src/stores/auth'

interface MockBody {
  ok: boolean
  status: number
  body: unknown
}

function mockResponse({ ok, status, body }: MockBody): Response {
  return {
    ok,
    status,
    text: async () => JSON.stringify(body),
  } as unknown as Response
}

// Route a mocked fetch by request path + method.
function routeFetch(handlers: Record<string, MockBody>): void {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? 'GET'
      const key = `${method} ${url}`
      const match = handlers[key]
      if (!match) {
        return mockResponse({ ok: false, status: 404, body: { error: { code: 'NOT_FOUND', message: key } } })
      }
      return mockResponse(match)
    }),
  )
}

describe('auth store', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    localStorage.clear()
    vi.unstubAllGlobals()
  })

  it('completes a direct (no-MFA) login and loads the user', async () => {
    routeFetch({
      'POST /api/v1/auth/login': {
        ok: true,
        status: 200,
        body: { token: 'session-123', mfa_required: false, mfa_token: null },
      },
      'GET /api/v1/auth/me': {
        ok: true,
        status: 200,
        body: { id: 'u1', email: 'a@b.c', roles: ['owner'], permissions: ['*'] },
      },
    })

    const auth = useAuthStore()
    const outcome = await auth.login('a@b.c', 'password-1234')

    expect(outcome.kind).toBe('complete')
    expect(auth.isAuthenticated).toBe(true)
    expect(localStorage.getItem('iris_token')).toBe('session-123')
    expect(auth.can('user:write')).toBe(true) // wildcard
  })

  it('requires the second factor then completes via verifyMfa', async () => {
    routeFetch({
      'POST /api/v1/auth/login': {
        ok: true,
        status: 200,
        body: { token: null, mfa_required: true, mfa_token: 'mfa-tok' },
      },
      'POST /api/v1/auth/mfa/verify': {
        ok: true,
        status: 200,
        body: { token: 'session-456', mfa_required: false, mfa_token: null },
      },
      'GET /api/v1/auth/me': {
        ok: true,
        status: 200,
        body: { id: 'u2', email: 'op@b.c', roles: ['operator'], permissions: ['vmta:read', 'vmta:write'] },
      },
    })

    const auth = useAuthStore()
    const outcome = await auth.login('op@b.c', 'password-1234')
    expect(outcome.kind).toBe('mfa_required')
    if (outcome.kind !== 'mfa_required') throw new Error('unreachable')

    await auth.verifyMfa(outcome.mfaToken, '123456')
    expect(auth.isAuthenticated).toBe(true)
    expect(auth.can('vmta:write')).toBe(true)
    expect(auth.can('user:write')).toBe(false) // operator lacks it
  })

  it('surfaces a 401 as an error on bad credentials', async () => {
    routeFetch({
      'POST /api/v1/auth/login': {
        ok: false,
        status: 401,
        body: { error: { code: 'UNAUTHENTICATED', message: 'invalid credentials' } },
      },
    })
    const auth = useAuthStore()
    await expect(auth.login('a@b.c', 'wrong')).rejects.toThrow('invalid credentials')
    expect(auth.isAuthenticated).toBe(false)
  })
})
