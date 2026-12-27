import { beforeEach, describe, expect, it, vi } from 'vitest'
import { setActivePinia, createPinia } from 'pinia'
import { mount } from '@vue/test-utils'

// NavSidebar calls useRoute() for active-section highlighting; the component is
// mounted without a real router here, so provide a minimal stationary route.
vi.mock('vue-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('vue-router')>()),
  useRoute: () => ({ path: '/', query: {} }),
}))

import NavSidebar from '../src/components/NavSidebar.vue'
import { useAuthStore } from '../src/stores/auth'
import type { CurrentUser } from '../src/stores/auth'

const RouterLinkStub = {
  props: ['to'],
  template: '<a :href="to"><slot /></a>',
}

function mountNav() {
  return mount(NavSidebar, {
    global: { stubs: { 'router-link': RouterLinkStub, RouterLink: RouterLinkStub } },
  })
}

describe('NavSidebar permission gating', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
  })

  it('hides items the user lacks permission for', () => {
    const auth = useAuthStore()
    // A viewer-like user: dashboard + user read, but NO audit:read.
    auth.user = {
      id: 'u1',
      email: 'viewer@b.c',
      roles: ['limited'],
      permissions: ['dashboard:read', 'user:read'],
    } satisfies CurrentUser

    const text = mountNav().text()
    expect(text).toContain('Dashboard')
    expect(text).toContain('Users')
    expect(text).toContain('MFA & Permissions') // no permission required
    expect(text).not.toContain('Audit Log') // audit:read missing → hidden
    expect(text).not.toContain('Self Test') // tools:read missing → Tools hidden
    expect(text).not.toContain('Config History') // vmta:read missing
    expect(text).not.toContain('Message Search') // mail:read missing
    expect(text).not.toContain('Queues') // queue:read missing
  })

  it('shows everything for an owner (wildcard)', () => {
    const auth = useAuthStore()
    auth.user = {
      id: 'owner',
      email: 'owner@b.c',
      roles: ['owner'],
      permissions: ['*'],
    } satisfies CurrentUser

    const text = mountNav().text()
    expect(text).toContain('Dashboard')
    expect(text).toContain('Users')
    expect(text).toContain('Audit Log')
    expect(text).toContain('Self Test') // Tools section visible to owner
    expect(text).toContain('Config History')
    expect(text).toContain('Message Search')
  })
})
