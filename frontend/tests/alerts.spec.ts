import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import type { Component } from 'vue'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => ({ params: { id: '7' }, query: {} }),
}))

import AlertBadge from '../src/components/AlertBadge.vue'
import AlertRules from '../src/pages/operations/AlertRules.vue'
import Alerts from '../src/pages/operations/Alerts.vue'
import Incident from '../src/pages/operations/Incident.vue'
import { lasted } from '../src/services/alerts'
import { apiFetch, ApiError } from '../src/services/http'
import { useAuthStore } from '../src/stores/auth'

const incident = (more = {}) => ({
  id: 7, rule_id: 'r1', rule: 'Node not seen', subject: 'n1', state: 'open', severity: 'critical',
  summary: 'Its Iris has not reported for 3 minutes.', value: null, started_at: '2026-01-01T10:00:00Z',
  opened_at: '2026-01-01T10:01:00Z', resolved_at: null, acknowledged_by: null, acknowledged_at: null,
  silenced: false, ...more,
})
const rule = (more = {}) => ({
  id: 'r1', name: 'Node not seen', kind: 'node_silent', params: {}, severity: 'critical', for_secs: 60,
  repeat_secs: null, channels: ['c1'], enabled: true, ...more,
})
const kinds = [
  { kind: 'node_silent', title: 'Node not seen', description: 'A node is silent.', limit: null, rate: false, days: false },
  {
    kind: 'bounce_rate', title: 'Bounce rate', description: 'Too many bounces.', rate: true, days: false,
    limit: { label: 'Percent', min: 0, max: 100, default: 10 },
  },
]
let replies: Record<string, unknown>
let failing: Record<string, ApiError>
let wrapper: VueWrapper

async function open(page: Component, permissions = ['*']): Promise<void> {
  setActivePinia(createPinia())
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  wrapper = mount(page, {
    global: {
      stubs: { RouterLink: { props: ['to'], template: '<a :href="to"><slot /></a>' } },
      directives: { 'focus-trap': {} },
    },
  })
  await flushPromises()
}
async function press(text: string): Promise<void> {
  const button = wrapper.findAll('button').find((b) => b.text().startsWith(text))
  expect(button, text).toBeDefined()
  await button?.trigger('click')
  await flushPromises()
}
const sent = (): [string, unknown][] =>
  vi.mocked(apiFetch).mock.calls.filter(([, o]) => o?.method).map(([p, o]) => [`${o?.method} ${p}`, o?.body])

beforeEach(() => {
  failing = {}
  replies = {
    '/alerts/kinds': { data: kinds },
    '/alerts/rules': {
      data: [rule()],
      meta: { channels: [{ id: 'c1', name: 'ops', enabled: true }], notifications: { mode: 'live', reason: null } },
    },
    '/alerts/incidents': { data: [incident()], meta: { total: 1, page: 1, limit: 50 } },
    '/alerts/silences': { data: [] },
    '/alerts/summary': { data: { critical: 1, warning: 2, info: 0, unacknowledged: 3 } },
  }
  vi.mocked(apiFetch).mockReset().mockImplementation(async (path: string, options) => {
    const key = `${options?.method ?? 'GET'} ${path}`
    if (failing[key]) throw failing[key]
    return options?.method ? { data: {} } : replies[path.split('?')[0]]
  })
})

describe('Alerts', () => {
  it('shows incidents and what is known about them', async () => {
    replies['/alerts/incidents'] = {
      data: [
        incident({ acknowledged_by: 'kim', silenced: true }),
        incident({ id: 6, state: 'resolved', resolved_at: '2026-01-01T12:05:00Z' }),
      ],
      meta: { total: 2, page: 1, limit: 50 },
    }
    await open(Alerts)
    expect(wrapper.text()).toContain('Open, acknowledged by kim, silenced')
    expect(wrapper.text()).toContain('Over after 2 h 5 min')
    expect(wrapper.find('a[href="/operations/alerts/7"]').text()).toBe('Node not seen: n1')
    expect(wrapper.find('.notice').exists()).toBe(false)
    await wrapper.find('select').setValue('resolved')
    await flushPromises()
    expect(vi.mocked(apiFetch).mock.calls.some(([p]) => p === '/alerts/incidents?page=1&state=resolved')).toBe(true)
  })

  it('says when nobody is told', async () => {
    const rules = (r: object, on: boolean, mode: string) => ({
      data: [rule(r)],
      meta: { channels: [{ id: 'c1', name: 'ops', enabled: on }], notifications: { mode, reason: null } },
    })
    for (const [reply, text] of [
      [rules({ channels: [] }, true, 'live'), 'nobody is notified'],
      [rules({}, false, 'live'), 'nobody is notified'],
      [rules({ enabled: false }, true, 'live'), 'nobody is notified'],
      [rules({}, true, 'disabled'), 'turned off'],
      [rules({}, true, 'simulated'), 'only simulated'],
    ] as const) {
      replies['/alerts/rules'] = reply
      await open(Alerts)
      expect(wrapper.find('.notice').text()).toContain(text)
      wrapper.unmount()
    }
  })

  it('silences and ends a silence', async () => {
    replies['/alerts/silences'] = {
      data: [{ id: 's1', rule_id: 'r1', subject: null, until: '2026-01-02T00:00:00Z', reason: 'disk', created_by: 'kim', created_at: '' }],
    }
    await open(Alerts)
    await press('End now')
    expect(sent()[0][0]).toBe('DELETE /alerts/silences/s1')
    await press('Silence…')
    const inputs = wrapper.findAll('aside input')
    expect(inputs[0].attributes('required')).toBeDefined()
    await inputs[0].setValue('n1')
    await inputs[1].setValue('new disk')
    const before = Date.now()
    await wrapper.find('aside form').trigger('submit')
    await flushPromises()
    const [call, body] = sent()[1] as [string, { until: string }]
    expect(call).toBe('POST /alerts/silences')
    expect(body).toMatchObject({ rule_id: null, subject: 'n1', reason: 'new disk' })
    expect(Math.round((new Date(body.until).getTime() - before) / 60_000)).toBe(239)
    expect(wrapper.find('aside').exists()).toBe(false)
  })

  it('offers nothing to readers', async () => {
    await open(Alerts, ['alerts:read'])
    expect(wrapper.findAll('button')).toHaveLength(0)
  })
})

describe('Incident', () => {
  beforeEach(() => {
    replies['/alerts/incidents/7'] = {
      data: {
        ...incident(),
        events: [
          { at: '2026-01-01T10:01:00Z', kind: 'opened', actor: null, text: 'It lasts for a minute.' },
          { at: '2026-01-01T10:02:00Z', kind: 'notified', actor: null, text: 'The start was sent to ops.' },
        ],
        context: [{ at: '2026-01-01T09:50:00Z', kind: 'config_version', text: 'Version 4 was applied by kim', version: 4 }],
      },
    }
  })

  it('has one time line with what was changed before', async () => {
    await open(Incident)
    const line = wrapper.findAll('ol li strong').map((e) => e.text())
    expect(line).toEqual(['Configuration', 'Began', 'Opened', 'Notified'])
    expect(wrapper.find('ol a').attributes('href')).toBe('/operations/config-history?version=4')
  })

  it('acknowledges once and says who was faster', async () => {
    failing['POST /alerts/incidents/7/acknowledge'] = new ApiError(409, 'ALREADY', 'kim@x.test already acknowledged it')
    await open(Incident)
    await press('Acknowledge')
    expect(wrapper.find('[role=alert]').text()).toBe('kim@x.test already acknowledged it')
  })

  it('keeps a note that could not be saved', async () => {
    failing['POST /alerts/incidents/7/notes'] = new ApiError(503, 'DB', 'not now')
    await open(Incident)
    const note = wrapper.find('textarea')
    await note.setValue('Disk is full')
    await note.element.form?.dispatchEvent(new Event('submit'))
    await flushPromises()
    expect(note.element.value).toBe('Disk is full')
    failing = {}
    await note.element.form?.dispatchEvent(new Event('submit'))
    await flushPromises()
    expect(note.element.value).toBe('')
    expect(sent()).toHaveLength(2)
  })
})

describe('Alert rules', () => {
  it('shows who is told', async () => {
    replies['/alerts/rules'] = {
      data: [rule(), rule({ id: 'r2', name: 'x', channels: ['gone'], for_secs: 77 })],
      meta: { channels: [{ id: 'c1', name: 'ops', enabled: false }], notifications: { mode: 'live', reason: null } },
    }
    await open(AlertRules)
    const cells = wrapper.findAll('tbody tr').map((r) => r.findAll('td').map((c) => c.text()))
    expect(cells[0].slice(2, 5)).toEqual(['1 minute', 'ops (off)', 'On'])
    expect(cells[1].slice(2, 4)).toEqual(['77 seconds', 'Nobody'])
  })

  it('adds a rule with the settings of its kind', async () => {
    await open(AlertRules)
    await press('Add rule')
    await wrapper.find('aside select').setValue('bounce_rate')
    await wrapper.find('aside input[type=checkbox]').setValue(true)
    await wrapper.find('aside form').trigger('submit')
    await flushPromises()
    expect(sent()).toEqual([
      ['POST /alerts/rules', {
        name: 'Bounce rate', kind: 'bounce_rate', params: { limit: 10, by: 'provider', min_messages: 100 },
        severity: 'warning', for_secs: 300, repeat_secs: null, channels: ['c1'], enabled: true,
      }],
    ])
  })

  it('leaves deleted channels out when a rule is saved', async () => {
    replies['/alerts/rules'] = {
      data: [rule({ channels: ['c1', 'gone'] })],
      meta: { channels: [{ id: 'c1', name: 'ops', enabled: true }], notifications: { mode: 'live', reason: null } },
    }
    await open(AlertRules)
    await press('Edit')
    await wrapper.find('aside form').trigger('submit')
    await flushPromises()
    expect(sent()[0]).toMatchObject(['PATCH /alerts/rules/r1', { channels: ['c1'], repeat_secs: null }])
  })
})

describe('The number in the header', () => {
  it('is there only with open incidents', async () => {
    await open(AlertBadge)
    expect(wrapper.text()).toBe('3 open alerts')
    expect(wrapper.find('a').classes()).toContain('critical')
    wrapper.unmount()
    replies['/alerts/summary'] = { data: { critical: 0, warning: 0, info: 0, unacknowledged: 0 } }
    await open(AlertBadge)
    expect(wrapper.find('a').exists()).toBe(false)
  })

  it('writes durations', () => {
    const at = (minutes: number) => lasted('2026-01-01T00:00:00Z', new Date(Date.UTC(2026, 0, 1) + minutes * 60_000).toISOString())
    expect([0, 5, 125, 1500].map(at)).toEqual(['less than a minute', '5 min', '2 h 5 min', '1 d 1 h'])
  })
})
