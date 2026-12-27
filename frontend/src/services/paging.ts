import { apiFetch } from './http'

export interface ListParams {
  page: number
  page_size: number
  q: string
  signal: AbortSignal
}

export function listPage<T>(path: string, params: ListParams) {
  const { page, page_size, q, signal } = params
  const query = new URLSearchParams({page:String(page), page_size:String(page_size)})
  if (q) query.set('q', q)
  return apiFetch<{data:T[]; meta:{total:number; page:number; page_size:number}}>(`${path}?${query}`, {signal})
}
