import { describe, expect, it } from 'vitest'
import { parseLookupSource, parseLookupTarget, compareSources, type Source } from '../src/services/simulator'

const id = '00000000-0000-4000-8000-000000000049'
const source: Source = { name: 'primary', ip: '192.0.2.49', share: 0.75, proxy: null, tls: 'Opportunistic', ehlo: 'fixture.test', limits: [] }

describe('delivery policy lookup', () => {
  it('accepts a source identity and rejects an address, name or ambiguous query', () => {
    expect(parseLookupSource(id)).toBe(id)
    for (const invalid of ['primary', '192.0.2.49', [id], null]) expect(parseLookupSource(invalid)).toBeNull()
  })

  it('accepts live and positive retained targets only', () => {
    expect(parseLookupTarget('active')).toBe('active')
    expect(parseLookupTarget('pending')).toBe('pending')
    expect(parseLookupTarget('17')).toBe(17)
    for (const invalid of ['17abc', '-2', '0', '99999999999999999', ['1'], null]) expect(parseLookupTarget(invalid)).toBeNull()
  })

  it('isolates a TLS change and compares shares by source rather than table order', () => {
    const sibling = { ...source, name: 'sibling', share: 0.25 }
    expect(compareSources([source, sibling], [sibling, { ...source, tls: 'Required' }])).toEqual([
      { name: 'primary', field: 'TLS', before: 'Opportunistic', after: 'Required' },
    ])
    expect(compareSources([source], [source])).toEqual([])
    expect(compareSources([source], [{ ...source, share: 0.751 }])).toEqual([
      { name: 'primary', field: 'Share', before: '75%', after: '75.1%' },
    ])
    expect(compareSources([source], [])).toEqual([
      { name: 'primary', field: 'Candidate', before: 'Possible', after: 'Unavailable' },
    ])
  })
})
