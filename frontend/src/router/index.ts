import { createRouter, createWebHistory, type RouteRecordRaw } from 'vue-router'
import { captureReturnFocus, rememberReturnFocus, restoreReturnFocus } from './context'
import { destinationFor, tabFor } from './navigation'
import { useAuthStore } from '../stores/auth'

// Route table grows per user story (US1 auth/security, US2 outbound, ...).
const routes: RouteRecordRaw[] = [
  { path: '/login', component: () => import('../pages/auth/Login.vue'), meta: { public: true } },
  { path: '/', component: () => import('../pages/Dashboard.vue') },
  { path: '/providers', component: () => import('../pages/Providers.vue') },
  { path: '/security/users', component: () => import('../pages/security/Users.vue') },
  { path: '/security/api-keys', component: () => import('../pages/security/ApiKeys.vue') },
  { path: '/security/mfa', component: () => import('../pages/security/Mfa.vue') },
  { path: '/security/audit', component: () => import('../pages/security/Audit.vue') },
  // US2 outbound config (a shared generic CRUD view keyed by meta.resource).
  {
    path: '/outbound/listeners',
    component: () => import('../pages/outbound/CrudList.vue'),
    meta: { resource: 'listeners' },
  },
  {
    path: '/outbound/vmtas',
    component: () => import('../pages/outbound/CrudList.vue'),
    meta: { resource: 'vmtas' },
  },
  { path: '/outbound/groups', component: () => import('../pages/outbound/Groups.vue') },
  {
    path: '/outbound/routing',
    component: () => import('../pages/outbound/CrudList.vue'),
    meta: { resource: 'routing' },
  },
  { path: '/outbound/warmup', component: () => import('../pages/outbound/Warmup.vue') },
  { path: '/outbound/sending-ips', component: () => import('../pages/outbound/SendingIps.vue') },
  { path: '/outbound/sending-ips/:id', name: 'sending-source', component: () => import('../pages/outbound/SendingIp.vue') },
  {
    path: '/outbound/blueprints',
    component: () => import('../pages/outbound/CrudList.vue'),
    meta: { resource: 'blueprints' },
  },
  {
    path: '/outbound/automation',
    component: () => import('../pages/outbound/CrudList.vue'),
    meta: { resource: 'automation' },
  },
  { path: '/operations/kumo-config', component: () => import('../pages/operations/KumoConfig.vue') },
  { path: '/operations/config-history', component: () => import('../pages/operations/ConfigHistory.vue') },
  // US3 observation
  { path: '/operations/messages', component: () => import('../pages/operations/Messages.vue') },
  {
    path: '/operations/messages/:id',
    component: () => import('../pages/operations/Investigation.vue'),
  },
  { path: '/operations/mail-logs', component: () => import('../pages/operations/MailLogs.vue') },
  { path: '/operations/workers', component: () => import('../pages/operations/Workers.vue') },
  { path: '/operations/worker-errors', redirect: '/operations/workers' },
  { path: '/operations/cluster', component: () => import('../pages/operations/ClusterHealth.vue') },
  // US4 deliverability (generic CRUD views + bespoke pages)
  { path: '/domain-safety/onboarding', component: () => import('../pages/domain-safety/Onboardings.vue') },
  { path: '/domain-safety/onboarding/:domain', component: () => import('../pages/domain-safety/Onboarding.vue') },
  { path: '/domain-safety/health', component: () => import('../pages/domain-safety/DomainHealth.vue') },
  { path: '/domain-safety/dkim', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'dkim' } },
  { path: '/domain-safety/suppressions', component: () => import('../pages/domain-safety/Suppressions.vue') },
  { path: '/domain-safety/tls', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'tls' } },
  { path: '/domain-safety/domain-check', component: () => import('../pages/domain-safety/DomainCheck.vue') },
  { path: '/tools/simulator', component: () => import('../pages/tools/Simulator.vue') },
  { path: '/tools/self-test', component: () => import('../pages/tools/SelfTest.vue') },
  { path: '/operations/bounces', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'bounces' } },
  { path: '/operations/alerts', component: () => import('../pages/operations/Alerts.vue') },
  { path: '/operations/alerts/:id', component: () => import('../pages/operations/Incident.vue') },
  { path: '/operations/alert-rules', component: () => import('../pages/operations/AlertRules.vue') },
  { path: '/operations/bounce-rules', component: () => import('../pages/operations/BounceRules.vue') },
  { path: '/operations/suppression-causes', component: () => import('../pages/operations/SuppressionCauses.vue') },
  { path: '/operations/dsn', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'dsn' } },
  { path: '/operations/feedback-loops', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'feedbackLoops' } },
  { path: '/operations/feedback-reports', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'feedbackReports' } },
  { path: '/operations/dmarc', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'dmarc' } },
  // US5 inbound
  { path: '/inbound/routes', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'inboundRoutes' } },
  { path: '/inbound/rspamd', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'rspamd' } },
  // US6 inbox monitoring
  { path: '/monitoring/accounts', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'monitoringAccounts' } },
  { path: '/monitoring/probes', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'monitoringProbes' } },
  // US7 operations
  { path: '/operations/queues', component: () => import('../pages/operations/Queues.vue') },
  { path: '/operations/console', component: () => import('../pages/operations/Operations.vue') },
  { path: '/operations/classifications', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'classifications' } },
  { path: '/operations/event-processors', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'eventProcessors' } },
  { path: '/operations/certificates', component: () => import('../pages/operations/Certificates.vue') },
  { path: '/operations/notifications', component: () => import('../pages/operations/Notifications.vue') },
  { path: '/operations/retention', component: () => import('../pages/operations/Retention.vue'), meta: { resource: 'retention' } },
  // US8 injection API
  { path: '/security/injection', component: () => import('../pages/outbound/CrudList.vue'), meta: { resource: 'injectionCredentials' } },
]

// Some sections appear only after the view's first read completes.
function sectionPosition(id: string) {
  const offset = { el: '#' + id, top: 72 }
  if (document.getElementById(id)) return offset
  return new Promise<typeof offset | { top: number }>(resolve => {
    const observer = new MutationObserver(() => {
      if (!document.getElementById(id)) return
      observer.disconnect()
      clearTimeout(timer)
      resolve(offset)
    })
    const timer = setTimeout(() => {
      observer.disconnect()
      resolve({ top: 0 })
    }, 2000)
    observer.observe(document.body, { childList: true, subtree: true })
  })
}

export const router = createRouter({
  history: createWebHistory(),
  routes,
  scrollBehavior(to, from, savedPosition) {
    if (savedPosition) return restoreReturnFocus(to.fullPath).then(() => savedPosition)
    const destination = destinationFor(to.path, to.query.view)
    const section = destination && tabFor(destination, to.path, to.query.view)?.section
    if (to.hash) return { el: to.hash, top: 72 }
    if (section) return sectionPosition(section)
    if (to.path !== from.path || from.query.view !== to.query.view) return { top: 0 }
  },
})

// Auth guard: unauthenticated users are sent to /login; a fresh session with a
// persisted token but no loaded user hydrates `me` before proceeding.
router.afterEach((to, from, failure) => {
  if (!failure && to.path !== from.path) rememberReturnFocus(from.fullPath)
})
router.beforeEach(async (to, from) => {
  if (to.path !== from.path) captureReturnFocus(from.fullPath)
  const auth = useAuthStore()
  if (to.meta.public) {
    return true
  }
  if (!auth.isAuthenticated) {
    return { path: '/login' }
  }
  if (!auth.user) {
    try {
      await auth.fetchMe()
    } catch {
      auth.logout()
      return { path: '/login' }
    }
  }
  return true
})
