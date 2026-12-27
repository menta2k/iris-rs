<script setup lang="ts">
import { ref } from 'vue'
import { createSilence, type AlertRule } from '../services/alerts'
import { ApiError } from '../services/http'

const props = defineProps<{ rules: AlertRule[]; ruleId?: string | null; subject?: string }>()
const emit = defineEmits<{ (e: 'saved' | 'close'): void }>()

const HOURS = [
  { label: '1 hour', hours: 1 },
  { label: '4 hours', hours: 4 },
  { label: '1 day', hours: 24 },
  { label: '7 days', hours: 168 },
  { label: '30 days', hours: 720 },
]
const rule = ref(props.ruleId ?? '')
const subject = ref(props.subject ?? '')
const hours = ref(4)
const reason = ref('')
const error = ref('')
const busy = ref(false)

async function save(): Promise<void> {
  busy.value = true
  error.value = ''
  try {
    // A minute less, because the clock of the server may be behind.
    const until = new Date(Date.now() + hours.value * 3_600_000 - 60_000).toISOString()
    await createSilence({ rule_id: rule.value || null, subject: subject.value.trim() || null, until, reason: reason.value })
    emit('saved')
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'Request failed'
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <aside v-focus-trap="{ onClose: () => emit('close') }" class="drawer" role="dialog" aria-modal="true" aria-labelledby="silence-title">
    <h3 id="silence-title">Silence</h3>
    <p class="soft">Incidents are still recorded, but nothing is sent. If the problem continues when the silence ends, it is sent then.</p>
    <form @submit.prevent="save">
      <label>
        Rule
        <select v-model="rule">
          <option value="">All rules</option>
          <option v-for="r in rules" :key="r.id" :value="r.id">{{ r.name }}</option>
        </select>
      </label>
      <label>
        About
        <input v-model="subject" type="text" maxlength="255" :required="!rule" placeholder="Everything" aria-describedby="silence-about" />
      </label>
      <p id="silence-about" class="soft">The exact name of a node, queue, domain or similar, as incidents show it.</p>
      <label>
        For
        <select v-model.number="hours">
          <option v-for="h in HOURS" :key="h.hours" :value="h.hours">{{ h.label }}</option>
        </select>
      </label>
      <label>Reason <input v-model="reason" type="text" required maxlength="200" /></label>
      <p v-if="error" class="error" role="alert">{{ error }}</p>
      <div class="buttons">
        <button type="submit" :disabled="busy">Silence</button>
        <button type="button" class="btn-ghost" @click="emit('close')">Cancel</button>
      </div>
    </form>
  </aside>
</template>

<style scoped>
.soft { color: var(--color-ink-soft); font-size: 0.85rem; }
.error { color: var(--color-danger); }
</style>
