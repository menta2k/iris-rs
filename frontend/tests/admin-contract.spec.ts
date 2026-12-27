import { afterEach, expect, it, vi } from 'vitest'
import contract from './fixtures/admin-contract.json'
import * as admin from '../src/services/admin'
import * as outbound from '../src/services/outbound'
import * as evidence from '../src/services/evidence'
import * as monitor from '../src/services/systemMonitor'
import { listWorkerErrors, streamEvents } from '../src/services/observe'
import { listPage } from '../src/services/paging'
import { RESOURCES as resources } from '../src/pages/outbound/resources'

afterEach(() => vi.unstubAllGlobals())

type Call = { method: string; path: string; body: Record<string, unknown>; query: URLSearchParams }
function covers(calls: Call[], spec = contract) {
  return spec.every(op => calls.some(call =>
    call.path === op.path && call.method === op.method &&
    (op.input === '-' || op.input.split(',').every(field => field.split(':')[0] in call.body)) &&
    (!op.paged || ['page', 'page_size', 'q'].every(key => call.query.has(key)))))
}

it('exercises the service methods and resource paths expected by the served contract', async () => {
  const calls: Call[] = []
  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    const { pathname, searchParams } = new URL(url, 'https://example.test')
    calls.push({
      method: init.method ?? 'GET', path: pathname.slice('/api/v1'.length).replace('/fixture', '/{id}'),
      body: JSON.parse(String(init.body ?? '{}')), query: searchParams,
    })
    return Response.json({ data: [], meta: { page: 1, page_size: 50, total: 0 } })
  })
  const signal = new AbortController().signal
  const params = { page: 1, page_size: 50, q: 'a', signal }
  const id = 'fixture'
  const password = 'example-password'
  const username = 'sample'
  await admin.changePassword(password, 'previous')
  await admin.createUser({ email: 'user@example.test', password, roles: [] })
  await admin.updateUser(id, { roles: [] })
  await admin.resetPassword(id, password)
  await admin.listRoles()
  await admin.listUsers(params)
  await admin.listAudit(params)
  await listWorkerErrors(params)
  await outbound.createResource(resources.monitoringAccounts.path, { provider: 'p', host: 'h', username, password })
  await outbound.createResource(resources.injectionCredentials.path, { name: 'sample', username, password })
  await admin.setInjectionEnabled(id, true)
  await outbound.setSigning(id, true)
  await outbound.runResourceAction(resources.blueprints.action!.path)
  for (const resource of Object.values(resources)) {
    if (resource.paged) await listPage(resource.path, params)
    if (resource.deletable) await outbound.deleteResource(resource.path, id)
    if (resource.credentials) await admin.rotatePassword(resource.path, id, password)
  }
  const processor = resources.eventProcessors
  await outbound.postAction([processor.path, id, processor.rowAction!.suffix].join('/'))
  await evidence.rawProbe(id, signal)
  await evidence.probeEvents(id, signal)
  await evidence.domainCounts(signal)
  await monitor.readMonitor()
  await monitor.saveMonitor({ enabled: true, notify_email: '', thresholds: {} })
  await monitor.testChannels()
  streamEvents(vi.fn(), vi.fn())()
  expect(covers(calls)).toBe(true)
  expect(covers(calls.slice(1))).toBe(false)
  expect(covers([{ ...calls[0], method: 'PUT' }, ...calls.slice(1)])).toBe(false)
  expect(covers([{ ...calls[0], body: {} }, ...calls.slice(1)])).toBe(false)
})

function validPage(reply: { data: Record<string, unknown>[]; meta: Record<string, unknown> }) {
  const fields = contract.find(op => op.paged && op.path === '/users')!.output.slice(2).split(',')
  return Number.isInteger(reply.meta.total) && reply.data.every(row => fields.every(field => {
    const [key, type] = field.split(':')
    return type === 'a' ? Array.isArray(row[key]) : typeof row[key] === (type === 'b' ? 'boolean' : 'string')
  }))
}

it('rejects wrong user field types and missing totals independently', () => {
  const user = { id: '1', email: 'x', roles: [], enabled: true, mfa_confirmed: false }
  const meta = { total: 1 }
  expect(validPage({ data: [user], meta })).toBe(true)
  expect(validPage({ data: [{ ...user, enabled: 'true' }], meta })).toBe(false)
  expect(validPage({ data: [user], meta: {} })).toBe(false)
})
