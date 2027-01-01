<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import BounceTester from './BounceTester.vue'
import { causeLabel, targetText } from '../services/suppressionCauses'
import { ApiError } from '../services/http'
import { lookupSuppression, sourceName, type SuppressionLookup } from '../services/suppressions'

const props = defineProps<{ address: string }>()

const found = ref<SuppressionLookup | null>(null)
const error = ref('')
const reply = ref<string | null>(null)
let latest = 0

const when = (at: string): string => new Date(at).toLocaleString()
const active = computed(() => found.value?.entries.filter((e) => e.active) ?? [])
const expired = computed(() => found.value?.entries.filter((e) => !e.active) ?? [])

async function load(): Promise<void> {
  const mine = ++latest
  error.value = ''
  found.value = null
  reply.value = null
  try {
    const reply = await lookupSuppression(props.address)
    if (mine === latest) found.value = reply
  } catch (e: unknown) {
    if (mine === latest) error.value = e instanceof ApiError ? e.message : 'Could not look up the address'
  }
}
watch(() => props.address, load, { immediate: true })
defineExpose({ load })
</script>

<template>
  <section class="card" aria-live="polite">
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-else-if="!found" class="soft">Looking up {{ address }}…</p>
    <template v-else>
      <h3>{{ found.address }} is {{ found.suppressed ? 'suppressed' : 'not suppressed' }}</h3>
      <p v-for="e in active" :key="e.id">
        Since {{ when(e.created_at) }}, {{ e.expires_at ? `until ${when(e.expires_at)}` : 'for ever' }}<template v-if="e.mailclass">, for the mail class {{ e.mailclass }}</template>.
        {{ sourceName(e.source) }}<template v-if="e.reason">: {{ e.reason }}</template>
      </p>
      <p v-if="found.cause" class="cause">
        <strong>What led to it:</strong> {{ found.cause.kind }}, {{ when(found.cause.at) }}
        <code v-if="found.cause.response">{{ found.cause.response }}</code>
      </p>
      <p v-for="e in expired" :key="e.id" class="soft">
        An earlier suppression ended {{ when(e.expires_at!) }}: {{ e.reason }}
      </p>
      <p v-if="found.soft_bounces" class="soft">
        {{ found.soft_bounces.count }} unclear failures since the last delivery, the last one
        {{ when(found.soft_bounces.last_at) }}.
      </p>
      <p v-for="r in found.rule_bounces" :key="r.pattern" class="soft">
        {{ r.count }} of {{ r.limit }} failures for the rule "{{ r.pattern }}", the last one {{ when(r.last_at) }}.
      </p>

      <h4>Recorded suppression decisions</h4>
      <ul v-if="found.decisions?.length">
        <li v-for="(event, index) in found.decisions" :key="index">
          {{ when(event.at) }} · {{ causeLabel(event.cause) || event.cause }} ·
          {{ event.suppressed ? 'Suppressed' : 'Watch only' }} · {{ targetText(event.target) }}
        </li>
      </ul>
      <p v-else class="soft">No retained policy decisions for this address.</p>
      <p v-if="!found.mail_visible" class="soft">
        What receivers answered is shown to users who may read Mail Logs.
      </p>
      <p v-else-if="!found.recent.length" class="soft">No results in the last 7 days.</p>
      <div v-else class="scroll">
        <table>
          <caption>Results of the last 7 days</caption>
          <thead><tr><th scope="col">Time</th><th scope="col">Result</th><th scope="col">Answer</th></tr></thead>
          <tbody>
            <tr v-for="(r, i) in found.recent" :key="i">
              <td>{{ when(r.at) }}</td><td>{{ r.kind }}</td><td class="answer">{{ r.response || '—' }}
                <button v-if="r.response" type="button" class="btn-ghost" @click="reply = r.response">Test reply</button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-if="reply" class="card">
        <button type="button" class="btn-ghost" @click="reply = null">Close tester</button>
        <BounceTester :response="reply" />
      </div>
    </template>
  </section>
</template>

<style scoped>
section {
  margin-bottom: 1.5rem;
}
h3 {
  margin: 0 0 0.5rem;
  overflow-wrap: anywhere;
}
.cause code {
  display: block;
  margin-top: 0.35rem;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
caption {
  padding: 0.5rem 0;
  text-align: left;
  font-weight: 600;
}
table {
  width: 100%;
}
.scroll {
  overflow-x: auto;
}
.answer {
  min-width: 16rem;
  overflow-wrap: anywhere;
}
.soft {
  color: var(--color-text-muted, #64748b);
  font-size: 0.85rem;
}
</style>
