// Certificates from an ACME authority (spec 010 US3).

import { apiFetch } from './http'

export const LETS_ENCRYPT = 'https://acme-v02.api.letsencrypt.org/directory'
export const LETS_ENCRYPT_STAGING = 'https://acme-staging-v02.api.letsencrypt.org/directory'

export interface Certificate {
  id: string
  domain: string
  status: 'pending' | 'active' | 'failed' | 'expired' | 'simulated'
  expires_at: string | null
  /** Why the last attempt failed; also set if only a renewal failed. */
  last_error: string | null
  next_attempt_at: string | null
  fingerprint: string | null
  cert_path: string
  key_path: string
}

export interface AcmeAccount {
  email: string
  directory_url: string
  registered: boolean
}

export interface DnsProvider {
  id: string
  name: string
  driver: string
}

async function data<T>(path: string, method?: 'POST' | 'PUT', body?: unknown): Promise<T> {
  return (await apiFetch<{ data: T }>(path, { method, body })).data
}

export const listCertificates = (): Promise<Certificate[]> => data('/acme/certificates')

export const requestCertificate = (
  domain: string,
  dns_provider_id: string | null,
): Promise<Certificate> => data('/acme/certificates', 'POST', { domain, dns_provider_id })

export const renewCertificate = (id: string): Promise<Certificate> =>
  data(`/acme/certificates/${id}/renew`, 'POST')

export const deleteCertificate = (id: string): Promise<void> =>
  apiFetch(`/acme/certificates/${id}`, { method: 'DELETE' })

export const getAccount = (): Promise<AcmeAccount | null> => data('/acme/account')

export const saveAccount = (email: string, directory_url: string): Promise<AcmeAccount> =>
  data('/acme/account', 'PUT', { email, directory_url })

export const listDnsProviders = (): Promise<DnsProvider[]> => data('/dns-providers')

export const createDnsProvider = (name: string, api_token: string): Promise<DnsProvider> =>
  data('/dns-providers', 'POST', { name, driver: 'cloudflare', api_token })

export const testDnsProvider = (id: string): Promise<{ zones: string[] }> =>
  data(`/dns-providers/${id}/test`, 'POST')

export const deleteDnsProvider = (id: string): Promise<void> =>
  apiFetch(`/dns-providers/${id}`, { method: 'DELETE' })
