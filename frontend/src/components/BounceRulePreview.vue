<script setup lang="ts">
import { ref, watch } from 'vue'
import { useLatestRequest } from '../composables/useLatestRequest'
import { previewBounceRule, type BouncePreview, type BounceRuleBody } from '../services/bounceRules'
import { ApiError } from '../services/http'

const props = defineProps<{ rule: BounceRuleBody; ruleId?: string }>()
const days = ref(7)
const result = ref<BouncePreview | null>(null)
const busy = ref(false)
const error = ref('')
const requests = useLatestRequest()

watch([() => props.rule, days], () => {
  requests.cancel()
  result.value = null
  error.value = ''
  busy.value = false
}, { deep: true })

async function compare() {
  const turn = requests.begin()
  result.value = null
  error.value = ''
  busy.value = true
  const draft = { ...props.rule, cause: props.rule.action === 'assign' ? props.rule.cause : null }
  try {
    const reply = await previewBounceRule(draft, days.value, props.ruleId, turn.signal)
    if (turn.current()) result.value = reply
  } catch (e: unknown) {
    if (turn.current()) error.value = e instanceof ApiError ? e.message : 'Could not preview the draft.'
  } finally {
    if (turn.current()) busy.value = false
  }
}
</script>

<template>
  <section class="preview card" aria-label="Rule preview">
    <h4>Preview this draft</h4>
    <p>Compare the draft against up to 100 recent final bounce replies.</p>
    <label>Sample period
      <select v-model.number="days">
        <option :value="1">Last day</option>
        <option :value="7">Last 7 days</option>
        <option :value="30">Last 30 days</option>
      </select>
    </label>
    <button type="button" class="btn-ghost" :disabled="busy || !rule.pattern.trim()" @click="compare">
      {{ busy ? 'Checking…' : 'Preview draft' }}
    </button>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="result" role="status">
      {{ result.sampled }} sampled · {{ result.changed }} changed · {{ result.unchanged }} unchanged
      <span v-if="result.sampled">· Cause changed on {{ result.cause_changed }} · Action or policy changed on {{ result.action_changed }}</span>
    </p>
  </section>
</template>

<style scoped>
.preview { margin: 1rem 0; }
.preview h4 { margin: 0; }
.preview label { display: block; margin: .5rem 0; }
</style>
