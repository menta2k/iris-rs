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
  readonly details: Record<string, unknown>

  constructor(
    status: number,
    code: string,
    message: string,
    details: Record<string, unknown> = {},
  ) {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.code = code
    this.details = details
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

  // The body is not guaranteed to be JSON: gateways/proxies (HAProxy, nginx) and
  // the dev server can return an HTML error page on 5xx. Parse defensively so a
  // non-JSON body surfaces as a clean ApiError, never a raw JSON SyntaxError.
  let payload: unknown = null
  if (text.length > 0) {
    try {
      payload = JSON.parse(text)
    } catch {
      if (!response.ok) {
        throw new ApiError(response.status, 'UNKNOWN', `request failed (${response.status})`)
      }
      throw new ApiError(response.status, 'MALFORMED_RESPONSE', 'The server returned a non-JSON response.')
    }
  }

  if (!response.ok) {
    const err = payload as Partial<ApiErrorBody> | null
    const code = err?.error?.code ?? 'UNKNOWN'
    const message = err?.error?.message ?? `request failed (${response.status})`
    throw new ApiError(response.status, code, message, err?.error?.details)
  }

  return payload as T
}
