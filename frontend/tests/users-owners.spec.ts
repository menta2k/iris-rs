import { beforeEach, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { useAuthStore } from '../src/stores/auth'
import Users from '../src/pages/security/Users.vue'

vi.mock('vue-router', () => ({ useRouter: () => ({ replace: vi.fn() }) }))
vi.mock('../src/services/admin', () => {
  const user = (id: string, role: string) => ({
    id, email: `${id}@example.com`, enabled: true, mfa_enrolled: false, mfa_confirmed: false, roles: [role],
  })
  const role = (name: string, permission: string) => ({
    id: name, name, description: null, builtin: true, permissions: [permission],
  })
  return {
    listUsers: vi.fn().mockResolvedValue({
      data: [user('boss', 'owner'), user('op', 'operator')], meta: { total: 2, page: 1, page_size: 25 },
    }),
    listRoles: vi.fn().mockResolvedValue([role('owner', '*'), role('operator', 'vmta:write')]),
    createUser: vi.fn(), resetPassword: vi.fn(), updateUser: vi.fn(),
  }
})

beforeEach(() => setActivePinia(createPinia()))

async function open(...permissions: string[]) {
  useAuthStore().user = { id: 'me', email: 'me@example.com', roles: [], permissions }
  const page = mount(Users)
  await page.get('button').trigger('click')
  await flushPromises()
  return page
}

it('lets only owners manage owners', async () => {
  const page = await open('user:read', 'user:write')
  const [boss, op] = page.findAll('tbody tr')
  expect(boss.findAll('.user-actions button')).toHaveLength(0)
  expect(op.findAll('.user-actions button')).toHaveLength(3)
  expect(page.find('option[value="owner"]').attributes('disabled')).toBeDefined()
  expect(page.find('option[value="operator"]').attributes('disabled')).toBeUndefined()
})

it('lets an owner manage everybody', async () => {
  const page = await open('*')
  expect(page.findAll('tbody tr')[0].findAll('.user-actions button')).toHaveLength(3)
  expect(page.find('option[value="owner"]').attributes('disabled')).toBeUndefined()
})
