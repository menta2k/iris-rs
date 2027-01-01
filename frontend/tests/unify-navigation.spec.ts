import { describe, expect, it } from 'vitest'
import inventory from '../../specs/043-unify-navigation/contracts/navigation.md?raw'
import { router } from '../src/router'
import { contextTarget } from '../src/router/context'
import { destinationFor, navigationFor, routeAllowed, tabFor } from '../src/router/navigation'

const owner = () => true

describe('navigation compatibility', () => {
  it('maps every old sidebar link into one of 24 destinations', () => {
    const paths = new Set([...inventory.matchAll(/^\| (?:Monitor|Deliverability|Mail flow|Operations|Administration) \| .*? \| .*? \| .*? \| `([^\x60]+)`/gm)].map((match) => match[1]))
    expect(paths.size).toBe(49)
    expect(navigationFor(owner).flatMap(group => group.destinations)).toHaveLength(24)
    for (const path of paths) {
      expect(destinationFor(path), path).toBeDefined()
      expect(router.resolve(path).matched, path).toHaveLength(1)
    }
  })

  it('finds authorized old names, without matching hidden tabs', () => {
    const settings = (permission: string) => permission === 'settings:read'
    expect(navigationFor(settings, 'Notifications')[0]?.destinations[0]?.tabs[0]?.path).toBe('/operations/notifications')
    expect(navigationFor(settings, 'Alert Rules')).toEqual([])
    expect(navigationFor(settings, 'DMARC')).toEqual([])
    expect(routeAllowed('/operations/alerts/42', settings)).toBe(false)
    expect(routeAllowed('/security/api-keys', settings)).toBe(true)
  })

  it('recognizes descendants and validates a section against its owning page', () => {
    expect(destinationFor('/operations/messages/id')?.label).toBe('Messages')
    expect(destinationFor('/operations/messages-extra')).toBeUndefined()
    const cluster = destinationFor('/operations/cluster')!
    expect(tabFor(cluster, '/operations/cluster', 'valkey')?.label).toBe('Valkey')
    expect(tabFor(cluster, '/operations/cluster', 'unknown')?.label).toBe('Nodes')
    expect(tabFor(cluster, '/operations/cluster', ['valkey'])?.label).toBe('Nodes')
  })
})

describe('contextual link targets', () => {
  it('links only known, permitted, available targets', () => {
    const canMail = (permission: string) => permission === 'mail:read'
    expect(contextTarget('message', 'a/b#c', canMail)).toEqual({ path: '/operations/messages/a%2Fb%23c' })
    expect(contextTarget('recipient', 'person+tag@example.test', canMail)).toEqual({
      path: '/operations/messages', query: { recipient: 'person+tag@example.test' },
    })
    expect(contextTarget('version', 142, canMail)).toBeUndefined()
    expect(contextTarget('version', 142, owner, false)).toBeUndefined()
    expect(contextTarget('version', '2.5', owner)).toBeUndefined()
    expect(contextTarget('rule', '//foreign.test', owner, false)).toBeUndefined()
    expect(contextTarget('vmta', '', owner)).toBeUndefined()
  })

  it.each([
    ['recipient', 'person@example.test', '/operations/messages'],
    ['message', 'spool-42', '/operations/messages/spool-42'],
    ['ip', 'vmta-id', '/outbound/sending-ips/vmta-id'],
    ['vmta', 'Marketing', '/outbound/vmtas'],
    ['domain', 'example.test', '/domain-safety/health'],
    ['provider', 'google', '/providers'],
    ['rule', 'Priority', '/outbound/routing'],
    ['version', '2', '/operations/config-history'],
    ['queue', 'example.test', '/operations/queues'],
    ['incident', '43', '/operations/alerts/43'],
    ['cause', 'mailbox_full', '/operations/suppression-causes'],
    ['node', 'mx-2', '/operations/cluster'],
  ] as const)('maps %s only when available and authorized', (kind, id, path) => {
    expect(contextTarget(kind, id, owner)).toMatchObject({ path })
    expect(contextTarget(kind, id, () => false)).toBeUndefined()
    expect(contextTarget(kind, id, owner, false)).toBeUndefined()
  })

  it('scopes a queue to its node and preserves the exact historical rule name', () => {
    expect(contextTarget('queue', 'example.test', owner, true, 'node-2')).toEqual({
      path: '/operations/queues', query: { search: 'example.test', node: 'node-2' },
    })
    expect(contextTarget('rule', 'Marketing 1', owner)).toEqual({
      path: '/outbound/routing', query: { rule: 'Marketing 1' },
    })
  })
})
