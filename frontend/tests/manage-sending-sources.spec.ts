import { describe, expect, it } from 'vitest'
import { groupsForSource, selectWarmups, sourceDependencies, sourceId, warmupMatches, warmupProgress, type Warmup } from '../src/services/sendingIps'

const primary = '00000000-0000-4000-8000-000000000001'
const sibling = '00000000-0000-4000-8000-000000000002'
const source = { vmta_id: primary, name: 'primary', ip: '192.0.2.47' }
const groups = [
  { id: 'group-one', name: 'first', enabled: true, members: [{ vmta_id: primary }] },
  { id: 'group-two', name: 'second', enabled: true, members: [{ vmta_id: sibling }] },
]
const rules = [
  { id: 'direct', name: 'Direct', enabled: true, egress_pool: 'primary' },
  { id: 'indirect', name: 'Indirect', enabled: true, egress_pool: 'first' },
  { id: 'other', name: 'Other', enabled: true, egress_pool: 'second' },
]

describe('sending source selection', () => {
  it('accepts a source ID and rejects an address, name, null and ambiguous query', () => {
    expect(sourceId(primary)).toBe(primary)
    for (const invalid of [source.ip, 'primary', null, undefined, [primary, sibling], '../primary']) {
      expect(sourceId(invalid)).toBeNull()
    }
  })

  it('joins group membership only by VMTA ID', () => {
    expect(groupsForSource(groups, primary)).toEqual([groups[0]])
    expect(groupsForSource(groups, sibling)).toEqual([groups[1]])
    expect(groupsForSource(groups, null)).toEqual([])
  })

  it('reports direct, indirect and default-route dependencies and incomplete visibility', () => {
    const route = { kind: 'group' as const, egress_pool: 'first' }
    expect(sourceDependencies(source, groups, rules, route)).toEqual({
      groups: [groups[0]], rules: rules.slice(0, 2), defaultRoute: 'first', incomplete: false,
    })
    expect(sourceDependencies(source, groups, null, null)).toEqual({
      groups: [groups[0]], rules: [], defaultRoute: null, incomplete: true,
    })
  })

  it('resolves a name collision in favor of the group', () => {
    const collision = [{ ...groups[1], name: 'primary' }]
    expect(sourceDependencies(source, collision, rules, { kind: 'vmta', egress_pool: 'primary' })).toEqual({
      groups: [], rules: [], defaultRoute: 'primary', incomplete: false,
    })
  })
})

describe('warm-up selection', () => {
  const running = {
    id: '00000000-0000-4000-8000-000000000004', vmta_id: primary, updated_at: '2027-01-01T01:00:00Z',
    status: 'active', plan: [50, 100], stage: 0, stage_since: null, applied: false, waits_for: 'apply',
  } satisfies Pick<Warmup, 'id' | 'vmta_id' | 'updated_at' | 'status' | 'plan' | 'stage' | 'stage_since' | 'applied' | 'waits_for'>
  const orphan = { ...running, id: '00000000-0000-4000-8000-000000000005', vmta_id: null }

  it('keeps unassigned schedules in the unfiltered list and fails closed on invalid scopes', () => {
    const schedules = [running, orphan]
    expect(selectWarmups(schedules)).toEqual(schedules)
    expect(selectWarmups(schedules, primary, running.id)).toEqual([running])
    expect(selectWarmups(schedules, primary, orphan.id)).toEqual([])
    expect(selectWarmups(schedules, sibling)).toEqual([])
    expect(selectWarmups(schedules, '192.0.2.47')).toEqual([])
    expect(selectWarmups(schedules, null, [running.id])).toEqual([])
  })

  it('detects changed state, reassignment, removal, or revision changes', () => {
    expect(warmupMatches(running, { ...running })).toBe(true)
    expect(warmupMatches(running, undefined)).toBe(false)
    expect(warmupMatches(running, { ...running, vmta_id: null })).toBe(false)
    expect(warmupMatches(running, { ...running, status: 'paused' })).toBe(false)
    expect(warmupMatches(running, { ...running, updated_at: '2027-01-01T01:01:00Z' })).toBe(false)
    expect(warmupMatches(orphan, { ...orphan })).toBe(true)
  })

  it('describes waits and applied state independently of a pause', () => {
    expect(warmupProgress(running)).toMatch(/configuration is applied/)
    expect(warmupProgress({ ...running, waits_for: 'vmta' })).toMatch(/VMTA is disabled/)
    expect(warmupProgress({ ...running, waits_for: 'shaping' })).toMatch(/shaping/)
    expect(warmupProgress({ ...running, status: 'paused', waits_for: null, applied: true })).toMatch(/Applied/)
    expect(warmupProgress({ ...running, status: 'completed', waits_for: null })).toMatch(/No limit/)
  })
})
