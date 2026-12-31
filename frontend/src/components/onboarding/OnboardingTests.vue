<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { ApiError } from '../../services/http'
import { FATE_LABELS, fetchOnboardingTests, sendOnboardingTest, type OnboardingTest } from '../../services/onboarding'

const props = defineProps<{ domain: string; recipient: string; canSend: boolean; pending: boolean }>()
const emit = defineEmits<{ changed: [] }>()

const to = ref(props.recipient)
const tests = ref<OnboardingTest[]>([])
const error = ref('')
const notice = ref('')
const busy = ref(false)

const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const when = (at: string): string => new Date(at).toLocaleString()

async function load(): Promise<void> {
  try {
    tests.value = await fetchOnboardingTests(props.domain)
  } catch (e: unknown) {
    // Without the right to read the mail log the step still tells its state.
    if (!(e instanceof ApiError && e.status === 403)) error.value = text(e)
  }
}
async function send(): Promise<void> {
  busy.value = true
  error.value = ''
  notice.value = ''
  try {
    await sendOnboardingTest(props.domain, to.value.trim())
    notice.value = 'Sent. Its delivery shows here within a minute or two.'
    await load()
    emit('changed')
  } catch (e: unknown) {
    error.value = text(e)
  } finally {
    busy.value = false
  }
}
async function refresh(): Promise<void> {
  await load()
  emit('changed')
}
onMounted(load)
</script>

<template>
  <div class="tests">
    <form v-if="canSend" @submit.prevent="send">
      <label for="onboarding-recipient">Send the test to (a mailbox you can read)</label>
      <div class="row">
        <input id="onboarding-recipient" v-model="to" type="email" required placeholder="you@example.org" autocomplete="email" />
        <button type="submit" :disabled="busy || pending || !to.trim()">{{ busy ? 'Sending…' : 'Send test message' }}</button>
      </div>
      <p v-if="pending" class="soft">The test uses the applied configuration: <RouterLink to="/operations/kumo-config">Apply config</RouterLink> first.</p>
      <p v-else class="soft">At most 5 tests an hour. Only this message takes the new route; other mail is not touched.</p>
    </form>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="notice" class="notice" role="status">{{ notice }}</p>
    <ul v-if="tests.length">
      <li v-for="t in tests" :key="t.id">
        <strong :class="t.fate.status">{{ FATE_LABELS[t.fate.status] }}</strong>
        <span> to {{ t.recipient }}, sent {{ when(t.sent_at) }}</span>
        <span v-if="t.fate.source" class="soft"> from {{ t.fate.source }}</span>
        <p v-if="t.fate.answer" class="soft">{{ t.fate.answer }}</p>
      </li>
    </ul>
    <button v-if="tests.length" type="button" class="btn-ghost" @click="refresh">Look again</button>
  </div>
</template>

<style scoped>
.tests { display: grid; gap: 8px; width: 100%; justify-items: start; }
form { display: grid; gap: 6px; width: 100%; }
label { font-weight: 600; }
.row { display: flex; flex-wrap: wrap; gap: 10px; }
.row input { flex: 1; min-width: min(100%, 220px); max-width: 360px; }
ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
p { margin: 0; overflow-wrap: anywhere; }
.delivered { color: var(--color-success); }
.deferred, .accepted { color: var(--color-warn); }
.bounced, .expired { color: var(--color-danger); }
.unknown, .soft { color: var(--color-ink-soft); }
.error { color: var(--color-danger); }
</style>
