import { describe, it, expect } from 'vitest'
import { RESOURCES } from '../src/pages/outbound/resources'

// Spec 007 (US2): the listener form exposes an "Allowed From domains" field that
// is shown only for submission listeners.
describe('listener allowed_from_domains field', () => {
  const field = RESOURCES.listeners.fields.find((f) => f.key === 'allowed_from_domains')

  it('exists on the listeners descriptor as a one-per-line list', () => {
    expect(field).toBeDefined()
    expect(field?.type).toBe('list')
  })

  it('is shown only when the listener kind is submission', () => {
    expect(field?.showWhen).toEqual({ field: 'kind', equals: ['submission'] })
  })
})
