import { describe, expect, it, vi } from 'vitest'
import { domainSection, loadDomainInventory, mergeDomainInventory, normalizeDomainName } from '../src/services/domainInventory'

describe('sending domain inventory', () => {
  it('joins normalized names, keeps every selector and retains key-only and pending domains', () => {
    const rows = mergeDomainInventory({
      setup: [{ domain: ' Example.test. ', state: 'in_progress' }, { domain: 'pending.test', state: 'in_progress' }],
      keys: [
        { id: 'one', domain: 'example.test', selector: 's1', enabled: true },
        { id: 'two', domain: 'EXAMPLE.TEST', selector: 's2', enabled: false },
        { id: 'three', domain: 'legacy.test', selector: 'legacy', enabled: true },
      ],
      health: [{ id: 'one', domain: 'example.test', selector: 's1', status: 'ok', checked_at: null }],
    })
    expect(rows.map(row => row.domain)).toEqual(['example.test', 'legacy.test', 'pending.test'])
    expect(rows[0].keys?.map(key => key.selector)).toEqual(['s1', 's2'])
    expect(rows[0].setup?.state).toBe('in_progress')
    expect(rows[1].setup).toBeNull()
  })

  it('keeps partial data and never requests inventories without permission', async () => {
    const forbidden = { setup: vi.fn(), keys: vi.fn(), health: vi.fn() }
    expect(await loadDomainInventory(false, forbidden)).toEqual({ rows: [], unavailable: [] })
    expect(forbidden.setup).not.toHaveBeenCalled()
    expect(forbidden.keys).not.toHaveBeenCalled()
    expect(forbidden.health).not.toHaveBeenCalled()

    const partial = await loadDomainInventory(true, {
      setup: async () => [{ domain: 'pending.test', state: 'in_progress' }],
      keys: async () => { throw new Error('redacted') },
      health: async () => [],
    })
    expect(partial.rows[0].keys).toBeUndefined()
    expect(partial.unavailable).toEqual(['keys'])
  })
})

describe('domain sections', () => {
  it('normalizes names and scopes only recognized, authorized sections', () => {
    const read = (permission: string) => permission === 'dkim:read'
    expect(normalizeDomainName('Example.TEST.')).toBe('example.test')
    expect(normalizeDomainName('example.test/path')).toBeUndefined()
    expect(normalizeDomainName('127.0.0.1')).toBeUndefined()
    expect(normalizeDomainName(['example.test'])).toBeUndefined()
    expect(domainSection('dns', 'Example.TEST.', read, 'mail')).toEqual({
      path: '/domain-safety/domain-check', query: { domain: 'example.test', selector: 'mail' },
    })
    expect(domainSection('reports', 'example.test', read)).toBeUndefined()
    expect(domainSection('setup', '//example.test', read)).toBeUndefined()
    expect(domainSection('reports', '', () => true)).toEqual({ path: '/operations/dmarc' })
  })
})
