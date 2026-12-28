// The DNS records that signed return addresses need (spec 026).
import { apiFetch } from './http'

export interface BounceDomain {
  /** null: used for all mail. */
  from_domain: string | null
  bounce_domain: string
  mx: string[]
  spf: string | null
}
export interface ReturnAddresses {
  enabled: boolean
  /** Turned on by the configuration file only. */
  from_file: boolean
  /** Why a bounce domain is left out. */
  problem: string | null
  domains: BounceDomain[]
}

export const getReturnAddresses = async () =>
  (await apiFetch<{ data: ReturnAddresses }>('/global-settings/return-addresses')).data

/** As in a zone file. */
export function zoneLines(domains: BounceDomain[]): string {
  const lines = domains.flatMap(({ bounce_domain, mx, spf }) => [
    ...mx.map((host) => `${bounce_domain}. IN MX 10 ${host}.`),
    ...(spf ? [`${bounce_domain}. IN TXT "${spf}"`] : []),
  ])
  return [...new Set(lines)].join('\n')
}
