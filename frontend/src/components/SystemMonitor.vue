<script setup lang="ts">
import { ask } from '../services/feedback'
import { computed, onMounted, ref, watch } from 'vue'
import { readMonitor, saveMonitor, testChannels, type MonitorSettings } from '../services/systemMonitor'
import { useAuthStore } from '../stores/auth'

const auth = useAuthStore()
const writable = computed(() => auth.can('settings:write'))
const settings = ref<MonitorSettings>()
const thresholds = ref('')
const error = ref('')
const message = ref('')
const busy = ref(false)

const emit = defineEmits<{ dirty: [value: boolean] }>()
const initial = ref('')
const snapshot = computed(() => JSON.stringify([settings.value, thresholds.value]))
const dirty = computed(() => !!settings.value && snapshot.value !== initial.value)
watch(dirty, value => emit('dirty', value))

const parsed = computed<Record<string, unknown> | null>(() => {
  try {
    const value = JSON.parse(thresholds.value)
    return value && typeof value === 'object' && !Array.isArray(value) ? value : null
  } catch {
    return null
  }
})
const numeric = computed(() => Object.entries(parsed.value ?? {}).filter(([,v]) => typeof v === 'number'))
function editThreshold(key: string, event: Event) {
  const value = (event.target as HTMLInputElement).valueAsNumber
  if (Number.isFinite(value)) thresholds.value = JSON.stringify({...parsed.value, [key]: value}, null, 2)
}

function assign(data: MonitorSettings) {
  settings.value = data
  thresholds.value = JSON.stringify(data.thresholds, null, 2)
  initial.value = snapshot.value
}

async function run(action: () => Promise<void>) {
  if (busy.value) return
  busy.value = true
  error.value = message.value = ''
  try {
    await action()
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Monitor request failed.'
  } finally {
    busy.value = false
  }
}

function load() {
  void run(async () => assign((await readMonitor()).data))
}

function save() {
  const data = settings.value
  if (!writable.value || !data) return
  void run(async () => {
    const value = parsed.value
    if (!value) {
      throw new Error('Thresholds must be a JSON object.')
    }
    const {enabled, notify_email} = data
    assign((await saveMonitor({ enabled, notify_email, thresholds:value })).data)
    message.value = 'Monitor settings saved.'
  })
}

async function test() {
  if (!writable.value || busy.value || !(await ask('Send a test notification to every enabled channel?', 'Send test'))) return
  void run(async () => {
    const {data} = await testChannels()
    message.value = data.simulated ? `Simulation only. ${data.summary}` : data.summary
  })
}
onMounted(load)
</script>

<template>
  <fieldset>
    <legend>System monitor</legend>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="message" role="status">{{ message }}</p>
    <button v-if="!settings && !busy" type="button" @click="load">Retry</button>
    <form v-if="settings" @submit.prevent="save">
      <label><input v-model="settings.enabled" type="checkbox" :disabled="!writable || busy" /> Enabled</label>
      <label>Notification email
        <input v-model="settings.notify_email" type="email" :disabled="!writable || busy" />
      </label>
      <label v-for="[key, value] in numeric" :key="key">{{ key.replaceAll('_', ' ') }}
        <input type="number" step="any" required :value="value" :disabled="!writable || busy" @input="editThreshold(key, $event)" />
      </label>
      <label>Thresholds (JSON)
        <textarea v-model="thresholds" :aria-invalid="!parsed" rows="5" spellcheck="false" :disabled="!writable || busy" />
      </label>
      <span v-if="!parsed" class="error">Enter a JSON object with threshold names and values.</span>
      <span v-if="dirty">Unsaved changes</span>
      <button v-if="writable" type="submit"  :disabled="busy">Save monitor settings</button>
    </form>
    <template v-if="writable">
      <p>Tests use all enabled notification channels, independently of this form.</p>
      <button class="btn-ghost" type="button" :disabled="busy" @click="test">Test channels</button>
    </template>
  </fieldset>
</template>

<style scoped>
form {display:grid; gap:.75rem;}
p {margin:.75rem 0;}
</style>
