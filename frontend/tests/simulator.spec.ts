import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'

vi.mock('../src/services/http', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/services/http')>()),
  apiFetch: vi.fn(),
}))

import KumoConfig from '../src/pages/operations/KumoConfig.vue'
import Simulator from '../src/pages/tools/Simulator.vue'
import { ApiError, apiFetch, type RequestOptions } from '../src/services/http'
import { headerLines, parseHeaders, sharePercent, sourceDetails } from '../src/services/simulator'
import { useAuthStore } from '../src/stores/auth'

const api = vi.mocked(apiFetch)
const RouterLink = { props: ['to'], template: '<a :href="to"><slot /></a>' }

const simulation = (pool: string) => ({
  decision: 'accepted',
  code: 250,
  text: null,
  listener: '0.0.0.0:25',
  route: null,
  destination: null,
  queue: 'example.org',
  pool,
  sources: [
    { name: 'a', ip: '192.0.2.1', share: 0.75, proxy: null, tls: 'Required', ehlo: null, limits: ['max_message_rate 5/h'] },
  ],
  signatures: [{ domain: 'example.com', selector: 's1' }],
  sender_after: null,
  headers_added: [],
  steps: [{ event: 'pool', text: `The rule chooses ${pool}.` }],
  unknown: [],
})
const both = {
  results: [
    { target: 'active', revision: 'r1', result: simulation('one') },
    { target: 'pending', revision: 'r2', result: simulation('two') },
  ],
  differences: ['pool'],
}
const saved = {
  id: 't1',
  name: 'Bulk',
  message: {
    sender: '',
    recipient: 'b@example.org',
    headers: [{ name: 'X-Class', value: 'bulk' }],
    client_ip: null,
    listener: '192.0.2.9:25',
    login: null,
    spam_result: 'clean',
  },
  expected: { decision: 'accepted', pool: 'one' },
  created_by: 'me@b.c',
  updated_at: '2026-12-27T10:00:00Z',
}
const failed = {
  id: 't1',
  name: 'Bulk',
  passed: false,
  expected: saved.expected,
  actual: { decision: 'accepted', pool: 'two', route: null, text: null },
}

let page: VueWrapper
let replies: Record<string, unknown>

const button = (text: string) => page.findAll('button').find((b) => b.text() === text)
async function click(text: string): Promise<void> {
  await button(text)!.trigger('click')
  await flushPromises()
}
async function submit(selector: string): Promise<void> {
  await page.get(selector).trigger('submit')
  await flushPromises()
}
async function open(component: object, ...permissions: string[]): Promise<void> {
  useAuthStore().user = { id: 'u', email: 'a@b.c', roles: [], permissions }
  page = mount(component, { global: { stubs: { RouterLink } } })
  await flushPromises()
}
const sent = (path: string): unknown[] =>
  api.mock.calls.filter(([p, o]) => p === path && o?.method).map(([, o]) => (o as RequestOptions).body)

beforeEach(() => {
  setActivePinia(createPinia())
  replies = { '/simulator/run': { data: both }, '/simulator/tests': { data: [] } }
  api.mockReset()
  api.mockImplementation(async (path: string) => {
    const reply = replies[path]
    if (reply instanceof Error) throw reply
    if (reply === undefined) throw new ApiError(404, 'NOT_FOUND', `no ${path}`)
    return reply
  })
})
afterEach(() => {
  page?.unmount()
  vi.restoreAllMocks()
})

describe('policy simulator', () => {
  it('compares the active configuration with the one not applied', async () => {
    await open(Simulator, 'routing:read')
    await page.get('input[required]').setValue(' b@example.org ')
    await page.get('textarea').setValue('X-Class: bulk\n\nSubject: a: b')
    await submit('form')
    expect(sent('/simulator/run')).toEqual([
      {
        message: {
          sender: '',
          recipient: 'b@example.org',
          headers: [
            { name: 'X-Class', value: 'bulk' },
            { name: 'Subject', value: 'a: b' },
          ],
          client_ip: null,
          listener: null,
          login: null,
          spam_result: 'clean',
        },
        targets: ['active', 'pending'],
        inspect: true,
      },
    ])
    const marked = page.findAll('.differs')
    expect(marked).toHaveLength(1)
    expect(marked[0].text()).toContain('VMTA group')
    expect(marked[0].text()).toContain('differs')
    expect(page.get('.result').text()).toContain('a (192.0.2.1): 75%, encryption required, max message rate 5/h')
    expect(page.get('.steps').text()).toContain('The rule chooses two.')
    expect(button('Save as test')).toBeUndefined()
  })

  it('says what is wrong with the headers and the message', async () => {
    await open(Simulator, 'routing:read')
    await page.get('textarea').setValue('no header')
    await submit('form')
    expect(page.get('[role="alert"]').text()).toContain('one header a line')
    expect(sent('/simulator/run')).toHaveLength(0)
    await page.get('textarea').setValue('')
    replies['/simulator/run'] = new ApiError(400, 'VALIDATION', 'the recipient must be an address')
    await submit('form')
    expect(page.get('[role="alert"]').text()).toBe('the recipient must be an address')
  })

  it('drops an answer that comes after another test was opened', async () => {
    replies['/simulator/tests'] = { data: [saved] }
    let answer: (v: unknown) => void = () => undefined
    replies['/simulator/run'] = new Promise((done) => (answer = done))
    await open(Simulator, '*')
    await submit('form')
    await click('Open')
    answer({ data: both })
    await flushPromises()
    expect(page.find('.result').exists()).toBe(false)
    expect(button('Simulate')).toBeDefined()
  })

  it('says if nothing was applied yet', async () => {
    const results = [{ target: 'active', revision: null, result: null }, both.results[1]]
    replies['/simulator/run'] = { data: { results, differences: [] } }
    await open(Simulator, 'routing:read')
    await submit('form')
    expect(page.get('.result').text()).toContain('Nothing was applied yet.')
    expect(page.get('.result').text()).not.toContain('do the same')
  })

  it('offers listeners, versions and nodes', async () => {
    replies['/listeners'] = { data: [{ name: 'mx', bind: '0.0.0.0', port: 25, enabled: true }] }
    replies['/kumo-config/versions?page=1&page_size=20'] = {
      data: [{ version: 5, active: true }, { version: 4, active: false }],
      meta: { total: 2 },
    }
    replies['/cluster/nodes'] = { data: [{ node_id: 'n1' }, { node_id: 'n2' }] }
    await open(Simulator, '*')
    const selects = page.findAll('form.form select')
    await selects[0].setValue('0.0.0.0:25')
    await selects[2].setValue(4)
    await selects[3].setValue('')
    await selects[4].setValue('n2')
    await submit('form')
    expect(sent('/simulator/run')[0]).toMatchObject({
      message: { listener: '0.0.0.0:25' },
      targets: [4],
      node: 'n2',
    })
  })

  it('opens, changes and runs saved tests', async () => {
    replies['/simulator/tests'] = { data: [saved] }
    replies['/simulator/tests/t1'] = { data: saved }
    replies['/simulator/tests/run'] = { data: [failed], revision: 'r2', suppressions_checked: false }
    await open(Simulator, 'routing:read', 'routing:write')
    await submit('.tests form')
    expect(page.get('.tests').text()).toContain('Not as expected')
    expect(page.get('.tests').text()).toContain('Accepted, group two')
    expect(page.get('.tests').text()).toContain('Suppressions were not checked')

    await click('Open')
    expect(page.get('textarea').element.value).toBe('X-Class: bulk')
    expect(page.get('form.form select').element).toHaveProperty('value', '192.0.2.9:25')
    await submit('form')
    await click('Save as test')
    await submit('.drawer form')
    expect(sent('/simulator/tests/t1')).toEqual([
      { name: 'Bulk', message: saved.message, expected: { decision: 'accepted', pool: 'two' } },
    ])
    expect(page.find('.drawer').exists()).toBe(false)

    await click('Save as test')
    await page.get('.drawer input[type="checkbox"]').setValue(false)
    replies['/simulator/tests'] = new ApiError(409, 'CONFLICT', 'there already is a test named Bulk')
    await submit('.drawer form')
    expect(page.get('.drawer [role="alert"]').text()).toContain('there already is a test')
  })
})

describe('saved tests before Apply', () => {
  const preview = {
    content: '',
    checksum: 'abc',
    init_checksum: 'abc',
    lint_issues: [],
    valid: true,
    revision: 'r2',
    active_version: null,
    changes: [],
    restart_required: false,
  }
  beforeEach(() => {
    replies['/kumo-config/preview'] = preview
    replies['/kumo-config/status'] = { data: { drift: true, behind: [] } }
    replies['/kumo-config/apply'] = { status: 'applied', version: 2, version_created: true }
    replies['/simulator/tests'] = { data: [saved] }
  })

  it('asks before applying what breaks a test', async () => {
    replies['/simulator/tests/run'] = { data: [failed], revision: 'r2', suppressions_checked: true }
    await open(KumoConfig, '*')
    expect(page.text()).toContain('1 of 1 not as expected')
    expect(page.get('.failed').text()).toContain('expected Accepted, group one, but it is Accepted, group two')
    const ask = vi.spyOn(window, 'confirm').mockReturnValue(false)
    await click('Apply configuration')
    expect(sent('/kumo-config/apply')).toHaveLength(0)
    expect(button('Apply configuration')!.attributes('disabled')).toBeUndefined()
    ask.mockReturnValue(true)
    await click('Apply configuration')
    expect(sent('/kumo-config/apply')).toHaveLength(1)
  })

  it('does not ask if all pass', async () => {
    const passed = { ...failed, passed: true }
    replies['/simulator/tests/run'] = { data: [passed], revision: 'r2', suppressions_checked: true }
    await open(KumoConfig, '*')
    const ask = vi.spyOn(window, 'confirm')
    await click('Apply configuration')
    expect(page.text()).toContain('All 1 as expected')
    expect(ask).not.toHaveBeenCalled()
    expect(sent('/kumo-config/apply')).toHaveLength(1)
  })

  it('says if they could not be run', async () => {
    replies['/simulator/tests/run'] = new ApiError(503, 'BUSY', 'other simulations still run')
    await open(KumoConfig, '*')
    expect(page.text()).toContain('They could not be run: other simulations still run')
    const ask = vi.spyOn(window, 'confirm').mockReturnValue(false)
    await click('Apply configuration')
    expect(ask).toHaveBeenCalledWith('The saved tests could not be run. Apply anyway?')
    expect(sent('/kumo-config/apply')).toHaveLength(0)
  })

  it('does not show results of another configuration', async () => {
    replies['/simulator/tests/run'] = { data: [], revision: 'r3', suppressions_checked: true }
    await open(KumoConfig, '*')
    expect(page.text()).toContain('the configuration changed meanwhile')
  })
})

it('reads and shows headers, shares and sources', () => {
  expect(parseHeaders('A: 1\nB:')).toEqual([{ name: 'A', value: '1' }, { name: 'B', value: '' }])
  expect(parseHeaders(': x')).toBeNull()
  expect(headerLines([{ name: 'A', value: '1' }])).toBe('A: 1')
  expect([0, 0.001, 0.333, 1].map(sharePercent)).toEqual(['0%', '<1%', '33%', '100%'])
  const source = { name: 'a', ip: null, share: 1, proxy: 'p:1', tls: 'Other', ehlo: 'm.example', limits: [] }
  expect(sourceDetails(source)).toBe('Other, says m.example, through proxy p:1')
})
