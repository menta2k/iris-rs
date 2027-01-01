import { fetchDomainHealth, type DomainHealth } from './domainHealth'
import { fetchOnboardings, type Onboarding } from './onboarding'
import { listResource } from './outbound'

type Setup = Pick<Onboarding, 'domain' | 'state'> & Partial<Pick<Onboarding, 'pool' | 'started_by' | 'updated_at'>>
type Health = Pick<DomainHealth, 'id' | 'domain' | 'selector' | 'status' | 'checked_at'>
interface Key {
  id: string
  domain: string
  selector: string
  enabled: boolean
}

interface InventorySources {
  setup?: Setup[]
  keys?: Key[]
  health?: Health[]
}

export interface InventoryDomain {
  domain: string
  setup: Setup | null | undefined
  keys: Key[] | undefined
  health: Health[] | undefined
}

export function normalizeDomainName(value: unknown): string | undefined {
  if (typeof value !== 'string') return
  const domain = value.trim().replace(/\.+$/, '').toLowerCase()
  const labels = domain.split('.')
  if (domain.length > 253 || labels.length < 2 || labels.every(label => /^\d+$/.test(label))) return
  if (labels.every(label => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))) return domain
}

export function mergeDomainInventory(sources: InventorySources): InventoryDomain[] {
  const domains = new Map<string, InventoryDomain>()
  function lookup(name: string) {
    const domain = normalizeDomainName(name)
    if (!domain) return
    const existing = domains.get(domain)
    if (existing) return existing
    const row: InventoryDomain = {
      domain,
      setup: sources.setup ? null : undefined,
      keys: sources.keys ? [] : undefined,
      health: sources.health ? [] : undefined,
    }
    domains.set(domain, row)
    return row
  }
  for (const setup of sources.setup ?? []) {
    const row = lookup(setup.domain)
    if (row && (!row.setup || (setup.updated_at ?? '') >= (row.setup.updated_at ?? ''))) row.setup = setup
  }
  for (const key of sources.keys ?? []) {
    const list = lookup(key.domain)?.keys
    if (list && !list.some(item => item.id === key.id)) list.push(key)
  }
  for (const health of sources.health ?? []) {
    const list = lookup(health.domain)?.health
    if (list && !list.some(item => item.id === health.id)) list.push(health)
  }
  return [...domains.values()].sort((a, b) => a.domain.localeCompare(b.domain))
}

const sources = { setup: fetchOnboardings, keys: () => listResource<Key>('/dkim-domains'), health: fetchDomainHealth }

export async function loadDomainInventory(canRead: boolean, read: {
  setup: () => Promise<Setup[]>
  keys: () => Promise<Key[]>
  health: () => Promise<Health[]>
} = sources) {
  if (!canRead) return { rows: [], unavailable: [] }
  // These endpoints return complete configuration inventories. Pagination belongs
  // to the merged view so a second selector never appears as a separate domain.
  async function rows<T>(load: () => Promise<T[]>): Promise<T[]> {
    const data = await load()
    if (!Array.isArray(data)) throw new Error('Invalid inventory response')
    return data
  }
  const [setup, keys, health] = await Promise.allSettled([rows(read.setup), rows(read.keys), rows(read.health)])
  const unavailable = [
    ...(setup.status === 'rejected' ? ['setup'] : []),
    ...(keys.status === 'rejected' ? ['keys'] : []),
    ...(health.status === 'rejected' ? ['health'] : []),
  ]
  return {
    rows: mergeDomainInventory({
      setup: setup.status === 'fulfilled' ? setup.value : undefined,
      keys: keys.status === 'fulfilled' ? keys.value : undefined,
      health: health.status === 'fulfilled' ? health.value : undefined,
    }),
    unavailable,
  }
}

const sections = {
  health: { path: '/domain-safety/health', permission: 'dkim:read' },
  keys: { path: '/domain-safety/dkim', permission: 'dkim:read' },
  dns: { path: '/domain-safety/domain-check', permission: 'dkim:read' },
  setup: { path: '/domain-safety/onboarding', permission: 'dkim:read' },
  reports: { path: '/operations/dmarc', permission: 'mail:read' },
  routing: { path: '/outbound/routing', permission: 'routing:read' },
} as const

export function domainSection(
  section: keyof typeof sections, value: unknown, can: (permission: string) => boolean, selector?: unknown,
): { path: string; query?: Record<string, string> } | undefined {
  const { path, permission } = sections[section]
  if (!can(permission)) return
  const domain = normalizeDomainName(value)
  if (value && !domain) return
  if (!domain) return { path }
  const query = { domain }
  if (section === 'setup') return { path: path + '/' + domain }
  if (section === 'dns' && typeof selector === 'string' && /^[a-zA-Z0-9_-]{1,63}$/.test(selector)) {
    return { path, query: { domain, selector } }
  }
  return { path, query }
}
