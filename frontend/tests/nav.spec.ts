import { beforeEach, describe, expect, it } from 'vitest'
import { setActivePinia, createPinia } from 'pinia'
import { mount } from '@vue/test-utils'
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
  })
})
