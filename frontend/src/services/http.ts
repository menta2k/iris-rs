// Thin typed fetch wrapper for the iris-rs REST API. Attaches the bearer token,
// and turns a non-2xx `{ error: { code, message } }` body into a typed error.

import { getToken } from './token'

const BASE = '/api/v1'

export type HttpMethod = 'GET' | 'POST' | 'PATCH' | 'PUT' | 'DELETE'

export interface ApiErrorBody {
  error: {
    code: string
    message: string
    details?: Record<string, unknown>
  }
}

export class ApiError extends Error {
  readonly code: string
  readonly status: number

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.code = code
  }
}

export interface RequestOptions {
  method?: HttpMethod
  body?: unknown
  /** Override the stored session token (used during the MFA step). */
  token?: string | null
}

export async function apiFetch<T>(path: string, options: RequestOptions = {}): Promise<T> {
  const { method = 'GET', body } = options
  const token = options.token !== undefined ? options.token : getToken()

  const headers: Record<string, string> = {}
  if (body !== undefined) {
    headers['content-type'] = 'application/json'
  }
  if (token) {
    headers.authorization = `Bearer ${token}`
  }

  const response = await fetch(`${BASE}${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  })

  const text = await response.text()
  const payload: unknown = text.length > 0 ? JSON.parse(text) : null

  if (!response.ok) {
    const err = payload as Partial<ApiErrorBody> | null
    const code = err?.error?.code ?? 'UNKNOWN'
    const message = err?.error?.message ?? `request failed (${response.status})`
    throw new ApiError(response.status, code, message)
  }

  return payload as T
}
