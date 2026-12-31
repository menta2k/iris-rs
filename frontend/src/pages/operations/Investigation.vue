<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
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
const auth = useAuthStore()
const found = ref<Investigation | null>(null)
const problem = ref('')

const id = computed(() => String(route.params.id ?? ''))

async function load(messageId: string): Promise<void> {
  found.value = null
  problem.value = ''
  try {
    const loaded = await getInvestigation(messageId)
    if (messageId === id.value) found.value = loaded
  } catch (e: unknown) {
    if (messageId === id.value) problem.value = e instanceof Error ? e.message : 'Unexpected error'
  }
}
watch(id, load, { immediate: true })

/** With seconds, because attempts can follow each other quickly. */
const time = (at: string | null): string =>
  at
    ? new Date(at).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'medium' })
    : '—'

const BADGES = { delivered: 'badge-ok', failed: 'badge-bad', waiting: 'badge-warn', deferred: 'badge-warn' }

/** A link to the page of a recorded name, if it still exists and may be opened. */
function link(named: Named | null, to: string, permission: string): string | null {
  return named?.exists && auth.can(permission) ? to : null
}
const NOT_RECORDED = 'Not recorded for this message'
</script>

<template>
  <section>
    <PageHeader
      title="Message investigation"
      description="How one message was submitted, routed and signed, and every attempt to deliver it, as recorded when it happened."
    />
    <p><RouterLink to="/operations/messages">← Message Search</RouterLink></p>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <p v-else-if="!found" class="soft">Loading…</p>
    <template v-else>
      <div class="card head">
        <span :class="['badge', BADGES[found.message.state]]">{{ STATE_NAMES[found.message.state] }}</span>
        <span v-if="!found.message.finished" class="soft">This message is not finished.</span>
        <dl>
          <dt>To</dt>
          <dd>{{ found.message.recipient ?? '—' }}</dd>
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
              <RouterLink v-if="link(found.routing.rule, '/outbound/routing', 'routing:read')" to="/outbound/routing">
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
              {{ found.routing.vmta.name }}
              <span v-if="!found.routing.vmta.exists" class="gone">no longer exists</span>
            </dd>
            <dd v-else class="soft">—</dd>
            <dt>Sending IP</dt>
            <dd :class="{ soft: !found.routing.source_address }">
              {{ found.routing.source_address ?? NOT_RECORDED }}
            </dd>
            <dt>Node</dt>
            <dd class="mono">{{ found.routing.node ?? '—' }}</dd>
            <dt>Configuration version</dt>
            <dd v-if="found.routing.config_version" data-name="version">
              <RouterLink
                v-if="found.routing.config_version.kept && auth.can('vmta:read')"
                to="/operations/config-history"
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
              {{ found.authentication.dkim.domain }}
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
            <dd class="wrap">{{ found.authentication.return_address || '(empty, a bounce message)' }}</dd>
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
              <div v-if="a.cause" class="soft">Cause: {{ causeLabel(a.cause) }}</div>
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
            <ul>
              <li v-for="s in found.delivery.steps" :key="`${s.record_type}-${s.at}`">
                {{ statusName(s.record_type) }} <span class="soft">{{ time(s.at) }}</span>
              </li>
            </ul>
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
