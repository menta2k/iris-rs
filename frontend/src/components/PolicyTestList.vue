<script setup lang="ts">
import { ask } from '../services/feedback'
import { computed, onMounted, ref } from 'vue'
import { ApiError } from '../services/http'
import {
  deleteTest,
  fetchTests,
  outcomeText,
  runTests,
  type PolicyTest,
  type TestOutcome,
} from '../services/simulator'

defineProps<{ writable: boolean }>()
const emit = defineEmits<{ use: [test: PolicyTest]; deleted: [id: string] }>()

const tests = ref<PolicyTest[] | null>(null)
const outcomes = ref<Record<string, TestOutcome>>({})
const target = ref<'pending' | 'active'>('pending')
const note = ref('')
const error = ref('')
const busy = ref(false)

const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const ran = computed(() => Object.keys(outcomes.value).length > 0)

async function load(): Promise<void> {
  outcomes.value = {}
  note.value = ''
  try {
    tests.value = await fetchTests()
    error.value = ''
  } catch (e: unknown) {
    error.value = text(e)
  }
}

async function run(): Promise<void> {
  busy.value = true
  error.value = ''
  note.value = ''
  outcomes.value = {}
  try {
    const reply = await runTests(target.value)
    outcomes.value = Object.fromEntries(reply.data.map((o) => [o.id, o]))
    if (reply.revision === null) note.value = 'Nothing was applied yet.'
    else if (!reply.suppressions_checked) {
      note.value = 'Suppressions were not checked, because you may not see them.'
    }
  } catch (e: unknown) {
    error.value = text(e)
  } finally {
    busy.value = false
  }
}

async function remove(test: PolicyTest): Promise<void> {
  if (!(await ask(`Delete the test ${test.name}?`, 'Delete'))) return
  try {
    await deleteTest(test.id)
    emit('deleted', test.id)
    await load()
  } catch (e: unknown) {
    error.value = text(e)
  }
}

defineExpose({ load })
onMounted(load)
</script>

<template>
  <div class="card tests">
    <h3>Saved tests</h3>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="tests && !tests.length" class="soft">
      None yet. Simulate a message and save it with the result you expect. Iris then warns before an
      Apply that would change it.
    </p>
    <template v-else-if="tests">
      <form class="run" @submit.prevent="run">
        <label>
          Configuration
          <select v-model="target">
            <option value="pending">Not applied yet</option>
            <option value="active">Active</option>
          </select>
        </label>
        <button type="submit" :disabled="busy">{{ busy ? 'Running…' : 'Run all' }}</button>
      </form>
      <p v-if="note" class="soft" role="status">{{ note }}</p>
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th scope="col">Test</th>
              <th scope="col">Expected</th>
              <th v-if="ran" scope="col">Result</th>
              <th scope="col"><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="t in tests" :key="t.id">
              <td>{{ t.name }} <span class="soft sub">to {{ t.message.recipient }}</span></td>
              <td>{{ outcomeText(t.expected) }}</td>
              <td v-if="ran">
                <template v-if="outcomes[t.id]">
                  <span :class="['badge', outcomes[t.id].passed ? 'badge-ok' : 'badge-bad']">
                    {{ outcomes[t.id].passed ? 'As expected' : 'Not as expected' }}
                  </span>
                  <span v-if="!outcomes[t.id].passed" class="soft sub">
                    {{ outcomes[t.id].actual ? outcomeText(outcomes[t.id].actual!) : 'There was no time to run it.' }}
                  </span>
                </template>
              </td>
              <td class="actions">
                <button type="button" class="btn-ghost" @click="emit('use', t)">Open</button>
                <button v-if="writable" type="button" class="btn-ghost" @click="remove(t)">Delete</button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>
  </div>
</template>

<style scoped>
.tests {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 0.75rem;
}
h3,
p {
  margin: 0;
}
.run {
  display: flex;
  flex-wrap: wrap;
  gap: 0.75rem;
  align-items: end;
}
.scroll {
  position: relative; /* keeps the hidden label inside */
  overflow-x: auto;
}
table {
  width: 100%;
}
td:not(.actions) {
  min-width: 9rem;
}
.actions {
  white-space: nowrap;
  text-align: right;
}
.actions button + button {
  margin-left: 0.4rem;
}
.sub {
  display: block;
}
.soft {
  color: var(--color-ink-soft);
  font-size: 0.85rem;
}
</style>
