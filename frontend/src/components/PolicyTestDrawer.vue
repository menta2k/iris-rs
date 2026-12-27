<script setup lang="ts">
import { ref } from 'vue'
import { ApiError } from '../services/http'
import {
  saveTest,
  type Decision,
  type PolicyTest,
  type SimulatedMessage,
  type Simulation,
} from '../services/simulator'

const props = defineProps<{
  message: SimulatedMessage
  /** Proposed as what is expected. */
  result: Simulation | null
  /** The test that the message came from. */
  from: PolicyTest | null
}>()
const emit = defineEmits<{ close: []; saved: [test: PolicyTest] }>()

const known = props.result && props.result.decision !== 'unknown' ? props.result : null
const name = ref(props.from?.name ?? '')
const decision = ref<Decision>(known?.decision ?? 'accepted')
const pool = ref(known?.pool ?? '')
const route = ref(known?.route ?? '')
const replace = ref(!!props.from)
const error = ref('')
const busy = ref(false)

async function save(): Promise<void> {
  busy.value = true
  error.value = ''
  const expected = {
    decision: decision.value,
    ...(pool.value.trim() ? { pool: pool.value.trim() } : {}),
    ...(route.value.trim() ? { route: route.value.trim() } : {}),
  }
  try {
    const id = replace.value ? props.from?.id : undefined
    emit('saved', await saveTest({ name: name.value.trim(), message: props.message, expected }, id))
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'Request failed'
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <aside
    v-focus-trap="{ onClose: () => emit('close') }"
    class="drawer"
    role="dialog"
    aria-modal="true"
    aria-labelledby="policy-test-title"
  >
    <h3 id="policy-test-title">Save test</h3>
    <p>Iris runs it before every Apply and warns if the result is another one.</p>
    <form @submit.prevent="save">
      <label>Name <input v-model="name" type="text" required maxlength="100" /></label>
      <label>
        Expected decision
        <select v-model="decision">
          <option value="accepted">Accepted</option>
          <option value="refused">Refused</option>
        </select>
      </label>
      <label>VMTA group (empty: any) <input v-model="pool" type="text" /></label>
      <label>Inbound route (empty: any) <input v-model="route" type="text" /></label>
      <label v-if="from" class="check">
        <input v-model="replace" type="checkbox" /> Replace the test “{{ from.name }}”
      </label>
      <p v-if="error" class="error" role="alert">{{ error }}</p>
      <div class="buttons">
        <button type="submit" :disabled="busy">Save</button>
        <button type="button" class="btn-ghost" @click="emit('close')">Cancel</button>
      </div>
    </form>
  </aside>
</template>

<style scoped>
.check {
  display: flex;
  gap: 0.5rem;
  align-items: center;
}
.check input {
  width: auto;
}
</style>
