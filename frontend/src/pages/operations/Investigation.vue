<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { contextTarget } from '../../router/context'
import { useLatestRequest } from '../../composables/useLatestRequest'
import { previousMessageView } from '../../composables/useMessageViews'
import { useRoute, useRouter } from 'vue-router'
import MessageEvidenceList from '../../components/MessageEvidenceList.vue'
import PageHeader from '../../components/PageHeader.vue'
import {
  getInvestigation,
  RESULT_NAMES,
  STATE_NAMES,
  type Investigation,
  type Named,
} from '../../services/investigation'
import { statusName } from '../../services/messages'
import { causeLabel } from '../../services/suppressionCauses'
import { useAuthStore } from '../../stores/auth'

const route = useRoute()
const router = useRouter()
const origin = computed(() => { void route.fullPath; return previousMessageView() })
const auth = useAuthStore()
const found = ref<Investigation | null>(null)
const problem = ref('')
const requests = useLatestRequest()

const id = computed(() => String(route.params.id ?? ''))

async function load(messageId: string): Promise<void> {
  const request = requests.begin()
  found.value = null
  problem.value = ''
  try {
    const loaded = await getInvestigation(messageId, request.signal)
    if (request.current()) found.value = loaded
  } catch (e: unknown) {
    if (request.current()) problem.value = e instanceof Error ? e.message : 'Unexpected error'
  }
}
watch(id, load, { immediate: true })

/** With seconds, because attempts can follow each other quickly. */
const time = (at: string | null): string =>
  at
    ? new Date(at).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'medium' })
    : '—'

const BADGES = { delivered: 'badge-ok', failed: 'badge-bad', waiting: 'badge-warn', deferred: 'badge-warn' }

function nameTarget(kind: 'rule' | 'vmta', named: Named) {
  return contextTarget(kind, named.name, auth.can, named.exists && found.value?.routing.config_version?.current === true)
}
const NOT_RECORDED = 'Not recorded for this message'
</script>

<template>
  <section>
    <PageHeader
      title="Message investigation"
      description="How one message was submitted, routed and signed, and every attempt to deliver it, as recorded when it happened."
    />
    <p>
      <button v-if="origin" type="button" class="btn-ghost" @click="router.back()">
        {{ origin.startsWith('/operations/mail-logs') ? 'Back to Live events' : 'Back to Message Search' }}
      </button>
      <RouterLink v-else to="/operations/messages">Message Search</RouterLink>
    </p>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <p v-else-if="!found" class="soft">Loading…</p>
    <template v-else>
      <div class="card head">
        <span :class="['badge', BADGES[found.message.state]]">{{ STATE_NAMES[found.message.state] }}</span>
        <span v-if="!found.message.finished" class="soft">This message is not finished.</span>
        <dl>
          <dt>To</dt>
          <dd>
            <RouterLink v-if="contextTarget('recipient', found.message.recipient, auth.can)" :to="contextTarget('recipient', found.message.recipient, auth.can)!" data-return-focus="recipient">
              {{ found.message.recipient }}
            </RouterLink>
            <template v-else>{{ found.message.recipient ?? '—' }}</template>
          </dd>
          <dt>From</dt>
          <dd>{{ found.message.sender || '(empty, a bounce message)' }}</dd>
          <dt>Submission ID</dt>
          <dd class="mono">{{ found.message.id }}</dd>
        </dl>
      </div>
      <p v-if="!found.recording.facts" class="card notice" data-notice="not-recorded">
        How this message was submitted, routed and signed was not recorded. Nothing here is filled in
        from today's configuration.
        <template v-if="!found.recording.facts_now">
          To record it for new mail, switch on “Record how messages were handled” in
          <RouterLink to="/operations/console">Global Settings</RouterLink> and use Apply config.
        </template>
      </p>

      <div class="parts">
        <article class="card" data-part="submission">
          <h3>1. Submission</h3>
          <dl>
            <dt>Submitted by</dt>
            <dd v-if="found.submission.by">{{ found.submission.by }} <span class="soft">(SMTP login)</span></dd>
            <dd v-else-if="found.submission.recorded">No login (relayed, or mail from outside)</dd>
            <dd v-else class="soft">{{ NOT_RECORDED }}</dd>
            <dt>Listener</dt>
            <dd :class="{ soft: !found.submission.via }">{{ found.submission.via ?? NOT_RECORDED }}</dd>
            <dt>Client address</dt>
            <dd :class="{ soft: !found.submission.client_address }">
              {{ found.submission.client_address ?? NOT_RECORDED }}
            </dd>
            <dt>Submitted at</dt>
            <dd>{{ time(found.submission.at) }}</dd>
          </dl>
        </article>

        <article class="card" data-part="routing">
          <h3>2. Routing</h3>
          <dl>
            <dt>Routing rule</dt>
            <dd v-if="found.routing.rule" data-name="rule">
              <RouterLink v-if="nameTarget('rule', found.routing.rule)" :to="nameTarget('rule', found.routing.rule)!" data-return-focus="routing-rule">
                {{ found.routing.rule.name }}
              </RouterLink>
              <template v-else>{{ found.routing.rule.name }}</template>
              <span v-if="!found.routing.rule.exists" class="gone">no longer exists</span>
            </dd>
            <dd v-else-if="found.routing.no_rule">No rule matched</dd>
            <dd v-else class="soft">{{ NOT_RECORDED }}</dd>
            <dt>Group</dt>
            <dd v-if="found.routing.group" data-name="group">
              {{ found.routing.group.name }}
              <span v-if="!found.routing.group.exists" class="gone">no longer exists</span>
            </dd>
            <dd v-else-if="found.routing.no_group">None: KumoMTA chose the sending IP by itself</dd>
            <dd v-else class="soft">{{ NOT_RECORDED }}</dd>
            <dt>VMTA</dt>
            <dd v-if="found.routing.vmta" data-name="vmta">
              <RouterLink v-if="nameTarget('vmta', found.routing.vmta)" :to="nameTarget('vmta', found.routing.vmta)!" data-return-focus="routing-vmta">
                {{ found.routing.vmta.name }}
              </RouterLink>
              <template v-else>{{ found.routing.vmta.name }}</template>
              <span v-if="!found.routing.vmta.exists" class="gone">no longer exists</span>
            </dd>
            <dd v-else class="soft">—</dd>
            <dt>Sending IP</dt>
            <dd :class="{ soft: !found.routing.source_address }">
              <RouterLink v-if="found.routing.source_address && auth.can('vmta:read')"
                :to="{ path: '/outbound/sending-ips', query: { address: found.routing.source_address } }" data-return-focus="routing-ip">
                {{ found.routing.source_address }}
              </RouterLink>
              <template v-else>{{ found.routing.source_address ?? NOT_RECORDED }}</template>
            </dd>
            <dt>Node</dt>
            <dd class="mono">
              <RouterLink v-if="contextTarget('node', found.routing.node, auth.can)" :to="contextTarget('node', found.routing.node, auth.can)!" data-return-focus="routing-node">{{ found.routing.node }}</RouterLink>
              <template v-else>{{ found.routing.node ?? '—' }}</template>
            </dd>
            <template v-if="found.routing.provider">
              <dt>Provider</dt>
              <dd>
                <RouterLink v-if="contextTarget('provider', found.routing.provider, auth.can)" :to="contextTarget('provider', found.routing.provider, auth.can)!" data-return-focus="routing-provider">
                  {{ found.routing.provider }}
                </RouterLink>
                <template v-else>{{ found.routing.provider }}</template>
              </dd>
            </template>
            <dt>Configuration version</dt>
            <dd v-if="found.routing.config_version" data-name="version">
              <RouterLink
                v-if="found.routing.config_version.kept && auth.can('vmta:read')"
                :to="{ path: '/operations/config-history', query: { version: found.routing.config_version.number } }"
                data-return-focus="config-version"
              >
                Version {{ found.routing.config_version.number }}
              </RouterLink>
              <template v-else>Version {{ found.routing.config_version.number }}</template>
              <span v-if="!found.routing.config_version.current" class="gone">
                the configuration has changed since
              </span>
              <span v-if="!found.routing.config_version.kept" class="soft">
                (no longer in Config History)
              </span>
            </dd>
            <dd v-else class="soft">{{ NOT_RECORDED }}</dd>
          </dl>
          <p v-if="found.routing.config_version" class="soft">
            The version in force when the message was submitted. During the seconds of an Apply it
            can be the one before or after.
          </p>
        </article>

        <article class="card" data-part="authentication">
          <h3>3. Authentication</h3>
          <dl>
            <dt>DKIM signature</dt>
            <dd v-if="found.authentication.dkim?.signed" data-name="dkim">
              <RouterLink v-if="contextTarget('domain', found.authentication.dkim.domain, auth.can, found.authentication.dkim.exists)"
                :to="contextTarget('domain', found.authentication.dkim.domain, auth.can)!" data-return-focus="dkim-domain">{{ found.authentication.dkim.domain }}</RouterLink>
              <template v-else>{{ found.authentication.dkim.domain }}</template>
              <span class="soft">selector {{ found.authentication.dkim.selector }}</span>
              <span v-if="!found.authentication.dkim.exists" class="gone">
                this key is no longer the one of the domain
              </span>
            </dd>
            <dd v-else-if="found.authentication.dkim">
              Not signed: Iris has no key for the From domain or a parent of it
            </dd>
            <dd v-else class="soft">{{ NOT_RECORDED }}</dd>
            <dt>Return address</dt>
            <dd class="wrap">{{ found.authentication.return_address === null ? NOT_RECORDED : found.authentication.return_address || '(empty, a bounce message)' }}</dd>
          </dl>
        </article>

        <article class="card wide" data-part="delivery">
          <h3>4. Delivery</h3>
          <p v-if="!found.delivery.complete && found.delivery.attempt_count" class="soft" data-notice="attempts">
            {{ found.delivery.attempt_count }} attempts were made; only those shown here were recorded.
          </p>
          <ol class="attempts">
            <li v-for="a in found.delivery.attempts" :key="`${a.number}-${a.at}`">
              <div>
                <strong>Attempt {{ a.number }}</strong>
                <span :class="['badge', BADGES[a.result]]">{{ RESULT_NAMES[a.result] }}</span>
                <span class="soft">{{ time(a.at) }}</span>
              </div>
              <div class="soft">
                <template v-if="a.peer">to {{ a.peer }}</template>
                <template v-if="a.source_address"> from {{ a.source_address }}</template>
                <template v-if="a.vmta"> ({{ a.vmta }})</template>
              </div>
              <div v-if="a.response" class="wrap answer">{{ a.response }}</div>
              <div v-if="a.cause" class="soft">
                Cause:
                <RouterLink v-if="contextTarget('cause', a.cause, auth.can)" :to="contextTarget('cause', a.cause, auth.can)!" :data-return-focus="'cause-' + a.number">{{ causeLabel(a.cause) }}</RouterLink>
                <template v-else>{{ causeLabel(a.cause) }}</template>
              </div>
            </li>
          </ol>
          <p v-if="!found.delivery.attempts.length && !found.delivery.result" class="soft">
            No attempt has been recorded yet.
          </p>
          <p v-if="found.delivery.result && !found.delivery.attempts.some((a) => a.result !== 'deferred')" data-result>
            <strong>{{ statusName(found.delivery.result.record_type) }}</strong>
            <span class="soft"> {{ time(found.delivery.result.at) }}</span>
            <span v-if="found.delivery.result.response" class="wrap answer">
              {{ found.delivery.result.response }}
            </span>
          </p>
          <p v-if="!found.message.finished" data-notice="waiting">
            Still waiting<template v-if="found.delivery.next_attempt">; next attempt
              {{ time(found.delivery.next_attempt) }}</template>.
          </p>
          <details v-if="found.delivery.steps.length">
            <summary>Other events ({{ found.delivery.steps.length }})</summary>
            <MessageEvidenceList :entries="found.delivery.steps.map(step => ({
              ...step, kind: step.record_type, title: statusName(step.record_type), detail: step.node,
            }))" />
          </details>
        </article>
      </div>
    </template>
  </section>
</template>

<style scoped>
.head {
  margin-bottom: 1rem;
}
.head .badge {
  margin-right: 0.5rem;
}
.notice {
  margin-bottom: 1rem;
  border-left: 3px solid var(--color-warn, #d97706);
}
.parts {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(18rem, 1fr));
  gap: 1rem;
}
.wide {
  grid-column: 1 / -1;
}
h3 {
  margin-bottom: 0.75rem;
}
dl {
  display: grid;
  grid-template-columns: minmax(7rem, max-content) 1fr;
  gap: 0.35rem 1rem;
  margin-top: 0.75rem;
}
dt {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
dd {
  margin: 0;
  overflow-wrap: anywhere;
}
.soft {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
.gone {
  margin-left: 0.4rem;
  color: var(--color-warn, #d97706);
  font-size: 0.8125rem;
}
.mono {
  font-family: var(--font-mono);
  font-size: 0.8125rem;
}
.wrap {
  overflow-wrap: anywhere;
}
.answer {
  font-size: 0.8125rem;
}
.attempts {
  display: grid;
  gap: 0.75rem;
  padding: 0;
  list-style: none;
}
.attempts li {
  padding-left: 0.75rem;
  border-left: 2px solid var(--color-line);
}
.attempts li > div:first-child {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.25rem 0.5rem;
}
@media (max-width: 640px) {
  dl {
    grid-template-columns: 1fr;
    gap: 0.1rem;
  }
  dd {
    margin-bottom: 0.5rem;
  }
}
</style>
