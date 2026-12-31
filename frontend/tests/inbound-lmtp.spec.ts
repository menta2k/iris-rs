import { it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { useAuthStore } from '../src/stores/auth'
import { RESOURCES } from '../src/pages/outbound/resources'
import ResourceActions from '../src/components/ResourceActions.vue'

const spec = RESOURCES.inboundRoutes
const route = (kind: string) => ({ id: 'r1', domain: 'example.test', kind, destination: 'mail.internal:24' })
const buttons = (w: ReturnType<typeof mount>) => w.findAll('button').map(b => b.text())

beforeEach(() => {
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'a', email: 'a', roles: [], permissions: ['*'] }
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('offers LMTP as a delivery and says what to enter', () => {
  const kind = spec.fields.find(f => f.key === 'kind')!
  const lmtp = kind.options!.find(o => o.value === 'lmtp')!
  expect(lmtp.label).toContain('Dovecot')
  expect(lmtp.label).toContain('host:port')
  const destinations = spec.fields.filter(f => f.key === 'destination')
  expect(destinations).toHaveLength(1)
  expect(destinations[0].placeholder).toContain('LMTP: mail.internal:24')
  // The signing fields stay with webhooks.
  expect(spec.fields.find(f => f.key === 'webhook_sign')!.showWhen!.equals).toEqual(['webhook'])
})

it('shows "Test connection" only on LMTP routes', () => {
  const lmtp = mount(ResourceActions, { props: { row: route('lmtp'), spec, singular: 'route' } })
  expect(buttons(lmtp)).toContain('Test connection')
  const forward = mount(ResourceActions, { props: { row: route('forward'), spec, singular: 'route' } })
  expect(buttons(forward)).not.toContain('Test connection')
  expect(buttons(forward)).toContain('Delete')
})

it('hides the test from someone who cannot change routes', () => {
  useAuthStore().user = { id: 'v', email: 'v', roles: [], permissions: ['webhook:read'] }
  const w = mount(ResourceActions, { props: { row: route('lmtp'), spec, singular: 'route' } })
  expect(buttons(w)).not.toContain('Test connection')
})

it('tests the stored server of the route and reports the answer', async () => {
  const send = vi
    .fn()
    .mockResolvedValueOnce(Response.json({ data: { ok: true, greeting: '220 box Dovecot ready.', millis: 9 } }))
    .mockResolvedValueOnce(Response.json({ data: { ok: false, reason: 'connection refused' } }))
  vi.stubGlobal('fetch', send)
  const w = mount(ResourceActions, { props: { row: route('lmtp'), spec, singular: 'route' } })
  const test = w.findAll('button').find(b => b.text() === 'Test connection')!
  await test.trigger('click')
  await flushPromises()
  expect(send).toHaveBeenCalledWith('/api/v1/inbound-routes/r1/test', expect.objectContaining({ method: 'POST' }))
  expect(send.mock.calls[0][1].body).toBeUndefined()
  await test.trigger('click')
  await flushPromises()
  const notes = w.emitted('changed')!.map(e => e[0])
  expect(notes[0]).toEqual({ ok: true, text: 'The mailbox server answered: 220 box Dovecot ready.' })
  expect(notes[1]).toEqual({ ok: false, text: 'The mailbox server did not answer: connection refused' })
})
