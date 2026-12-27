import { apiFetch } from './http'

export interface ProbeEvent {
  id: string
  occurred_at: string
  event: string
  detail: unknown
}
export interface DmarcRecord {
  source_ip: string
  count: number
  disposition: string
  dkim_result: string
  spf_result: string
}

const probe = (id: string) => '/monitoring/probes/' + encodeURIComponent(id)
export const rawProbe = (id:string, signal:AbortSignal) =>
  apiFetch<{data:{raw:string|null}}>(probe(id) + '/raw',{signal})
export const probeEvents = (id:string, signal:AbortSignal) =>
  apiFetch<{data:ProbeEvent[]}>(probe(id) + '/events',{signal})
export const domainCounts = (signal:AbortSignal) =>
  apiFetch<{data:{domain:string; reports:number}[]}>('/dmarc/domains',{signal})
