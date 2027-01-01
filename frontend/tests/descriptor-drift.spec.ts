// Drift guard: every field the API accepts on a descriptor-driven CRUD resource
// MUST have a form control in its `resources.ts` descriptor.
//
// Why this exists: the UI's create/edit forms are generated from hand-written
// descriptors in `src/pages/outbound/resources.ts`, decoupled from the Rust
// request bodies in `crates/iris-api/src/handlers/*.rs`. When a field is added to
// a `*Body` struct, nothing forces the descriptor to match, so the UI silently
// stops exposing it (this bit us repeatedly: inbound-route delivery, VMTA proxy,
// ...). This test parses the `*Body` structs and fails if any field
// is neither in the matching descriptor nor explicitly allow-listed below.

import { readFileSync, readdirSync, existsSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mount, flushPromises } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { useAuthStore } from '../src/stores/auth'
import ResourceActions from '../src/components/ResourceActions.vue'
import contract from './fixtures/admin-contract.json'
import { describe, it, expect, vi } from 'vitest'
import { RESOURCES } from '../src/pages/outbound/resources'

const HANDLERS_DIR = join(
  dirname(fileURLToPath(import.meta.url)),
  '../../crates/iris-api/src/handlers',
)

/** Maps each API request body to the `resources.ts` descriptor that drives its form. */
const BODY_TO_RESOURCE: Record<string, string> = {
  ListenerBody: 'listeners',
  VmtaBody: 'vmtas',
  RoutingBody: 'routing',
  BlueprintBody: 'blueprints',
  AutomationBody: 'automation',
  DkimBody: 'dkim',
  TlsBody: 'tls',
  FeedbackLoopBody: 'feedbackLoops',
  RouteBody: 'inboundRoutes',
  AccountBody: 'monitoringAccounts',
  ProbeBody: 'monitoringProbes',
  ClassificationBody: 'classifications',
  ProcessorBody: 'eventProcessors',
  RetentionBody: 'retention',
  CredentialBody: 'injectionCredentials',
}

/**
 * Request bodies that are deliberately NOT backed by a generic CRUD descriptor.
 * A `*Body` that is neither here nor in BODY_TO_RESOURCE fails the test, forcing
 * a maintainer to decide where its fields surface in the UI.
 */
const NON_DESCRIPTOR_BODIES = new Set<string>([
  'NewKeyBody', // API Keys page
  'StartBody', // Onboardings.vue
  'ChoiceBody', // Onboarding.vue
  'AbandonBody', // Onboarding.vue
  'TestBody', // OnboardingTests.vue
  'DefaultRouteBody', // DefaultRoute.vue
  'SuppressionBody', // Suppressions.vue
  'AlertRuleBody', // AlertRules.vue
  'IncidentNoteBody', // Incident.vue
  'SilenceBody', // SilenceForm.vue
  'WarmupBody', // Warmup.vue
  'RunBody', // Simulator.vue
  'RunTestsBody', // Simulator.vue
  'WarmupPlanBody', // Warmup.vue
  'BounceRuleBody', // BounceRules.vue
  'CausePolicyBody', // SuppressionCauses.vue
  'RotationBody', // DkimRotation.vue
  'RuleOrderBody', // BounceRules.vue
  'RuleTestBody', // BounceRules.vue
  'PreviewBody', // BounceRulePreview.vue
  'ApplyBody', // KumoConfig.vue
  'RolloutBody', // KumoConfig.vue
  'MaintenanceBody', // ClusterHealth.vue
  'RestoreBody', // ConfigHistory.vue
  // Auth / session flows (pages/auth, pages/security/Mfa.vue)
  'LoginBody',
  'MfaVerifyBody',
  'ChangePasswordBody',
  'CodeBody',
  // Users — custom page pages/security/Users.vue
  'CreateUserBody',
  'UpdateUserBody',
  'ResetPasswordBody',
  // VMTA groups — custom page pages/outbound/Groups.vue
  'GroupBody',
  'GroupMemberBody',
  // Global settings + system monitor — custom console pages/operations/Operations.vue
  'SettingsBody',
  'MonitorBody',
  // Notification channels — custom page pages/operations/Notifications.vue
  'ChannelBody',
  // Certificates — custom page pages/operations/Certificates.vue
  'CertBody',
  'AcmeAccountBody',
  'DnsProviderBody',
  // Service lifecycle — buttons on pages/operations/KumoConfig.vue
  'ServiceControlBody',
  // Machine ingest / one-shot actions, not user forms
  'DsnIngestBody',
  'InjectBody',
  'DomainCheckBody',
  'DiagnoseBody',
  'RblBody',
  // Secondary per-row endpoints (dedicated password / enable toggle routes)
  'EnabledBody',
  'PasswordBody',
])

/**
 * Fields a descriptor may legitimately omit even though the API accepts them,
 * keyed by resource. Keep this SMALL and justified — each entry is a field the
 * UI intentionally does not expose. Empty today: every field is surfaced.
 */
const ALLOW_MISSING: Record<string, Set<string>> = {}

/** Parse `pub <field>:` names out of every `struct *Body { ... }`, honoring serde(rename). */
function extractBodies(src: string): Record<string, string[]> {
  const out: Record<string, string[]> = {}
  const re = /struct (\w+Body)\b[^{]*\{([\s\S]*?)\n\}/g
  let m: RegExpExecArray | null
  while ((m = re.exec(src))) {
    const name = m[1]
    const fields: string[] = []
    let pendingRename: string | null = null
    for (const raw of m[2].split('\n')) {
      const line = raw.trim()
      const rn = line.match(/#\[serde\([^)]*rename\s*=\s*"([^"]+)"/)
      if (rn) {
        pendingRename = rn[1]
        continue
      }
      const fm = line.match(/^pub\s+(\w+)\s*:/)
      if (fm) {
        fields.push(pendingRename ?? fm[1])
        pendingRename = null
      } else if (line && !line.startsWith('#[')) {
        pendingRename = null
      }
    }
    out[name] = fields
  }
  return out
}

function allBodies(): Record<string, string[]> {
  expect(existsSync(HANDLERS_DIR), `handlers dir not found at ${HANDLERS_DIR}`).toBe(true)
  const merged: Record<string, string[]> = {}
  for (const file of readdirSync(HANDLERS_DIR).filter((f) => f.endsWith('.rs'))) {
    const bodies = extractBodies(readFileSync(join(HANDLERS_DIR, file), 'utf8'))
    for (const [name, fields] of Object.entries(bodies)) {
      // First definition wins; duplicates (EnabledBody/PasswordBody) are non-descriptor.
      if (!(name in merged)) merged[name] = fields
    }
  }
  return merged
}

describe('UI descriptor ↔ API body drift guard', () => {
  const bodies = allBodies()

  it('parses the request bodies (sanity: found the handlers)', () => {
    expect(Object.keys(bodies).length).toBeGreaterThan(10)
    expect(bodies.VmtaBody).toContain('proxy_server')
  })

  it('every *Body is categorized (descriptor-backed or explicitly not)', () => {
    const uncategorized = Object.keys(bodies).filter(
      (name) => !(name in BODY_TO_RESOURCE) && !NON_DESCRIPTOR_BODIES.has(name),
    )
    expect(
      uncategorized,
      `New request body with no UI mapping: ${uncategorized.join(', ')}. ` +
        'Add it to BODY_TO_RESOURCE (and expose its fields in resources.ts) ' +
        'or to NON_DESCRIPTOR_BODIES in this test.',
    ).toEqual([])
  })

  for (const [body, resourceKey] of Object.entries(BODY_TO_RESOURCE)) {
    it(`${resourceKey} descriptor covers every ${body} field`, () => {
      const apiFields = bodies[body]
      expect(apiFields, `${body} not found in handlers`).toBeDefined()

      const resource = RESOURCES[resourceKey]
      expect(resource, `resources.ts has no "${resourceKey}"`).toBeDefined()

      const formKeys = new Set(resource.fields.map((f) => f.key))
      const allowed = ALLOW_MISSING[resourceKey] ?? new Set<string>()

      const missing = apiFields.filter((f) => !formKeys.has(f) && !allowed.has(f))
      expect(
        missing,
        `${resourceKey} form is missing API field(s): ${missing.join(', ')}. ` +
          `Add them to the "${resourceKey}" descriptor in resources.ts, ` +
          `or allow-list them in ALLOW_MISSING["${resourceKey}"] with a reason.`,
      ).toEqual([])
    })
  }
})

describe('admin row actions', () => {
  const actions = [
    ['inboundRoutes', 'Delete', 'DELETE', ''],
    ['classifications', 'Delete', 'DELETE', ''],
    ['eventProcessors', 'Delete', 'DELETE', ''],
    ['injectionCredentials', 'Delete', 'DELETE', ''],
    ['injectionCredentials', 'Disable', 'PUT', '/enabled'],
    ['dkim', 'Disable', 'PATCH', '/enabled'],
    ['eventProcessors', 'Test', 'POST', '/test'],
  ] as const
  it.each(actions)('%s renders and invokes %s with the documented permission', async (key, label, method, suffix) => {
    const spec = RESOURCES[key]
    const path = spec.path + '/{id}' + suffix
    const op = contract.find(entry => entry.method === method && entry.path === path)!
    setActivePinia(createPinia())
    const auth = useAuthStore()
    auth.user = { id: 'me', email: 'me', roles: [], permissions: [] }
    const wrapper = mount(ResourceActions, {
      props: { spec, row: { id: 'target', enabled: true }, singular: 'fixture' },
      global: { stubs: { teleport: true }, directives: { focusTrap: {} } },
    })
    const button = () => wrapper.findAll('button').find(b => b.text() === label)
    expect(button()).toBeUndefined()
    auth.user.permissions = [op.permission]
    await flushPromises()
    const send = vi.fn().mockResolvedValue(new Response(null, { status: 204 }))
    vi.stubGlobal('fetch', send)
    vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValue(true)
    try {
      if (method === 'DELETE') {
        await button()!.trigger('click')
        expect(send).not.toHaveBeenCalled()
      } else {
        vi.mocked(window.confirm).mockReset().mockReturnValue(true)
      }
      await button()!.trigger('click')
      await flushPromises()
      expect(send).toHaveBeenCalledWith('/api/v1' + path.replace('{id}', 'target'), expect.objectContaining({ method }))
    } finally {
      wrapper.unmount()
      vi.restoreAllMocks()
      vi.unstubAllGlobals()
    }
  })
})
