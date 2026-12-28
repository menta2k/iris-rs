<script setup lang="ts">
// Where mail goes that no routing rule matches (spec 027).
import { computed, onMounted, ref } from 'vue'
import { useUnsavedChanges } from '../composables/useUnsavedChanges'
import { loadOptions } from '../pages/outbound/optionSources'
import type { SelectOption } from '../pages/outbound/resources'
import { apiFetch, ApiError } from '../services/http'
import { useAuthStore } from '../stores/auth'

interface Route {
  egress_pool: string | null
  kind: 'vmta' | 'group' | null
  problem: string | null
}
const auth = useAuthStore()
const canWrite = computed(() => auth.can('routing:write'))
const route = ref<Route | null>(null)
const chosen = ref('')
const options = ref<SelectOption[]>([])
const busy = ref(false)
const message = ref('')
const error = ref('')
const dirty = computed(() => route.value !== null && chosen.value !== (route.value.egress_pool ?? ''))
useUnsavedChanges(() => dirty.value)

const groups = computed(() => {
  const names = [...new Set(options.value.map((o) => o.group ?? ''))]
  return names.map((name) => ({ name, options: options.value.filter((o) => (o.group ?? '') === name) }))
})
/** Shown even if the list could not be loaded, for example without the permission. */
const unlisted = computed(() => {
  const name = route.value?.egress_pool
  return name && !options.value.some((o) => o.value === name) ? name : null
})

async function run(request: () => Promise<{ data: Route }>, done = ''): Promise<void> {
  busy.value = true
  error.value = ''
  message.value = ''
  try {
    route.value = (await request()).data
    chosen.value = route.value.egress_pool ?? ''
    message.value = done
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'The default route could not be loaded or saved.'
  } finally {
    busy.value = false
  }
}
const save = () =>
  run(
    () => apiFetch('/default-route', { method: 'PUT', body: { egress_pool: chosen.value || null } }),
    'Default route saved. Use Apply config to put it into effect.',
  )

onMounted(async () => {
  const [list] = await Promise.all([
    loadOptions('egress-targets'),
    run(() => apiFetch<{ data: Route }>('/default-route')),
  ])
  options.value = list
})
</script>

<template>
  <form class="card default-route" @submit.prevent="save">
    <label for="default-route">Default route</label>
    <p id="default-route-hint" class="hint">
      For outgoing mail that no rule below matches: a VMTA group or a single VMTA, on every node.
    </p>
    <div class="row">
      <select id="default-route" v-model="chosen" aria-describedby="default-route-hint" :disabled="!canWrite || !route || busy">
        <option value="">None: address and name of the machine</option>
        <option v-if="unlisted" :value="unlisted">{{ unlisted }}</option>
        <optgroup v-for="g in groups" :key="g.name" :label="g.name">
          <option v-for="o in g.options" :key="o.value" :value="o.value">{{ o.label }}</option>
        </optgroup>
      </select>
      <button v-if="canWrite" type="submit" :disabled="!dirty || busy">Save default route</button>
    </div>
    <p v-if="route?.problem" class="error" role="alert">Not used: {{ route.problem }}.</p>
    <p v-else-if="route && !route.egress_pool" class="warning">
      Such mail does not use the EHLO domain of a VMTA, which receivers trust less.
    </p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="message" role="status">{{ message }}</p>
  </form>
</template>

<style scoped>
.default-route {
  padding: 1rem 1.25rem;
  margin-bottom: 1.25rem;
}
.default-route > label {
  font-weight: 600;
}
.hint {
  margin: 0.2rem 0 0.75rem;
  font-size: 0.8rem;
  color: var(--color-ink-soft);
}
.row {
  display: flex;
  flex-wrap: wrap;
  gap: 0.75rem;
}
.row select {
  flex: 1 1 14rem;
  min-width: 0;
  max-width: 28rem;
}
.default-route > p:not(.hint) {
  margin: 0.75rem 0 0;
  font-size: 0.875rem;
}
.warning {
  color: var(--color-warn);
}
</style>
