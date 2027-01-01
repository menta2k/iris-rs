import { describe, expect, it } from 'vitest'
import { allocationLabel, formatLimit } from '../src/services/effectiveLimits'

describe('sending limit evidence', () => {
  it('formats each measure in its own unit and treats absent or invalid numbers as unknown', () => {
    expect(formatLimit(120, 'messages_per_day')).toBe('120 messages / day')
    expect(formatLimit(4.5, 'messages_per_hour')).toBe('4.5 messages / hour')
    expect(formatLimit(8, 'connections')).toBe('8 connections')
    expect(formatLimit(0, 'messages')).toBe('0 messages')
    expect(formatLimit(null, 'messages')).toBe('Unknown')
    expect(formatLimit(-1, 'messages')).toBe('Unknown')
    expect(formatLimit(Number.NaN, 'connections')).toBe('Unknown')
  })

  it('only describes a division with a positive count and does not infer sharing', () => {
    expect(allocationLabel('split', 2)).toBe('Divided into 2 parts')
    expect(allocationLabel('shared', 1)).toBe('Shared across nodes')
    expect(allocationLabel('single', 1)).toBe('Single node')
    expect(allocationLabel('split', 0)).toBe('Allocation unknown')
    expect(allocationLabel('shared', null)).toBe('Allocation unknown')
    expect(allocationLabel('unknown', null)).toBe('Allocation unknown')
  })
})
