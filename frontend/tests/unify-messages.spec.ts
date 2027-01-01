import { describe, expect, it } from 'vitest'
import { eventMessageId, messageViewLink } from '../src/services/investigation'

const now = Date.parse('2027-01-01T10:30:00Z')

describe('message view filters', () => {
  it('carries shared criteria and keeps target-specific applied filters', () => {
    expect(messageViewLink('events', { recipient: 'user+tag@example.test', days: '7', sender: 'other' },
      { kind: 'Bounce', page: '4', recipient: 'old', q: 'smtp' }, now)).toEqual({
      path: '/operations/mail-logs',
      query: {
        recipient: 'user+tag@example.test', hours: '168', since: '2026-12-25T10:30:00.000Z',
        kind: 'Bounce', q: 'smtp',
      },
    })
  })

  it('preserves the live hour boundary and rejects malformed criteria', () => {
    expect(messageViewLink('search', { hours: '6', recipient: ['invalid'], q: 'hidden' }, {}, now)).toEqual({
      path: '/operations/messages',
      query: { hours: '6', since: '2027-01-01T05:00:00.000Z' },
    })
    expect(messageViewLink('search', { hours: 'junk', since: 'junk' }, {}, now).query).toEqual({})
  })

  it('keeps the previous page when the shared criteria have not changed', () => {
    const query = { recipient: 'a@example.test', hours: '24', since: '2026-12-31T10:30:00.000Z' }
    expect(messageViewLink('events', query, { ...query, page: '2' }, now).query.page).toBe('2')
  })
})

describe('event identity', () => {
  it('uses the stored transport ID, never the event ID or the Message-ID header', () => {
    expect(eventMessageId({ kumo_id: 'mail_2/f', id: 'event-2' })).toBe('mail_2/f')
    expect(eventMessageId({ id: 'event-2', message_id: '<header@example.test>' })).toBeUndefined()
    expect(eventMessageId({ kumo_id: '   ', id: 'event-2' })).toBeUndefined()
    expect(eventMessageId({ kumo_id: '..', id: 'event-2' })).toBeUndefined()
    expect(eventMessageId({ kumo_id: 'a\u0000b', id: 'event-2' })).toBeUndefined()
  })
})
