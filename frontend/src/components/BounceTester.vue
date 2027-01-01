<script setup lang="ts">
import { ref, watch } from 'vue'
import { useLatestRequest } from '../composables/useLatestRequest'
import { testBounceRules, type RuleTest } from '../services/bounceRules'
import { ApiError } from '../services/http'

const props = defineProps<{ response?: string }>()
const emit = defineEmits<{ tested: [RuleTest | null] }>()
const answer = ref(props.response ?? '')
const result = ref<RuleTest | null>(null)
const error = ref('')
const busy = ref(false)
const requests = useLatestRequest()

watch(() => props.response, value => { answer.value = value ?? '' })
watch(answer, () => {
  requests.cancel()
  result.value = null
  error.value = ''
  busy.value = false
  emit('tested', null)
})

async function test() {
  const turn = requests.begin()
  busy.value = true
  error.value = ''
  result.value = null
  emit('tested', null)
  try {
    const reply = await testBounceRules(answer.value, turn.signal)
    if (!turn.current()) return
    result.value = reply
    emit('tested', reply)
  } catch (e: unknown) {
    if (turn.current()) error.value = e instanceof ApiError ? e.message : 'Could not test this reply.'
  } finally {
    if (turn.current()) busy.value = false
  }
}

const policies = { policy: 'Cause policy', watch: 'Watch only', as_before: 'Existing rules and defaults' }
const actions = { suppress: 'Suppress', count: 'Count a failure', none: 'No suppression', policy: 'Follow cause policy' }
function time(seconds: number) {
  for (const [unit, scale] of [['day', 86400], ['hour', 3600], ['minute', 60]] as const) {
    if (seconds >= scale && seconds % scale === 0) {
      const n = seconds / scale
      return n + ' ' + unit + (n === 1 ? '' : 's')
    }
  }
  return seconds + ' seconds'
}
</script>

<template>
  <div class="reply-tester">
    <h3>Test SMTP response</h3>
    <p class="soft">Simulates a final failure with current settings. The address and its history are unchanged.</p>
    <form @submit.prevent="test">
      <label>What the server answered <textarea v-model="answer" rows="2" required maxlength="10000" placeholder="452 4.2.2 Mailbox full" /></label>
      <button type="submit" :disabled="busy || !answer.trim()">{{ busy ? 'Testing…' : 'Test' }}</button>
    </form>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <section v-if="result" aria-live="polite">
      <p role="status">{{ result.summary || result.explanation }}</p>
      <dl>
        <dt>Cause</dt><dd>{{ result.cause_label || 'Unknown' }}</dd>
        <dt>Rule</dt><dd>{{ result.assigned_by?.pattern || result.rule?.pattern || 'Built-in classification' }}</dd>
        <dt>Policy</dt><dd>{{ policies[result.outcome] }}</dd>
        <dt>Final failure</dt><dd>{{ actions[result.effective?.action ?? result.action] }}</dd>
        <template v-if="result.effective?.policy">
          <dt>{{ result.outcome === 'watch' ? 'Watched threshold' : 'Threshold' }}</dt>
          <dd>{{ result.effective.policy.threshold }} {{ result.effective.policy.threshold === 1 ? 'failure' : 'failures' }}
            <template v-if="result.effective.policy.period_secs"> within {{ time(result.effective.policy.period_secs) }}</template>
          </dd>
          <dt>Suppression durations</dt>
          <dd>{{ result.effective.policy.durations.map(duration => duration ? time(duration) : 'Permanent').join(', then ') }}</dd>
        </template>
        <template v-else-if="result.effective?.threshold">
          <dt>Threshold</dt><dd>{{ result.effective.threshold }} {{ result.effective.threshold === 1 ? 'failure' : 'failures' }}</dd>
          <dt>Duration</dt><dd>{{ result.effective.ttl_secs === null ? 'Permanent' : time(result.effective.ttl_secs) }}</dd>
        </template>
        <template v-else>
          <dt>Threshold</dt><dd>Not applicable</dd>
        </template>
      </dl>
      <p v-if="result.effective?.legacy_reason" class="soft">{{ result.effective.legacy_reason }}</p>
    </section>
  </div>
</template>

<style scoped>
form { display: flex; flex-wrap: wrap; gap: .75rem; align-items: end; }
label { flex: 1 1 15rem; }
dl { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 2fr); gap: .3rem .6rem; }
dd { margin: 0; overflow-wrap: anywhere; }
.soft { color: var(--color-ink-soft); }
</style>
