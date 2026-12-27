<script setup lang="ts">
import { ref } from 'vue'
import { ApiError } from '../services/http'
import { importSuppressions, type ImportResult } from '../services/suppressions'

const emit = defineEmits<{ close: []; changed: [] }>()

const file = ref<File | null>(null)
const replace = ref(false)
const busy = ref(false)
const error = ref('')
const result = ref<ImportResult | null>(null)

function choose(event: Event): void {
  file.value = (event.target as HTMLInputElement).files?.[0] ?? null
  result.value = null
  error.value = ''
}
async function run(): Promise<void> {
  if (!file.value) return
  busy.value = true
  error.value = ''
  result.value = null
  try {
    result.value = await importSuppressions(file.value, replace.value)
    emit('changed')
  } catch (e: unknown) {
    const tooLarge = e instanceof ApiError && e.status === 413
    error.value = tooLarge
      ? 'The file is larger than 20 MB. Split it.'
      : e instanceof ApiError ? e.message : 'The import failed'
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
    aria-labelledby="import-title"
  >
    <header class="head">
      <h3 id="import-title">Import suppressions</h3>
      <button type="button" class="btn-ghost" aria-label="Close" @click="emit('close')">✕</button>
    </header>
    <p class="soft">
      A CSV file with the column <code>address</code> or <code>email</code>, and optionally
      <code>reason</code>, <code>expires_at</code> and <code>mailclass</code>. A list with one address
      per line works as well. Up to 200,000 addresses.
    </p>
    <form @submit.prevent="run">
      <label>File <input type="file" accept=".csv,.txt,text/csv,text/plain" @change="choose" /></label>
      <label class="check">
        <input v-model="replace" type="checkbox" />
        Replace entries that Iris has already
      </label>
      <p class="soft">
        {{ replace
          ? 'The file decides about its addresses, even if they are blocked for less time then.'
          : 'Addresses are only ever blocked for longer, and entries made by hand stay as they are.' }}
      </p>
      <button type="submit" :disabled="!file || busy">{{ busy ? 'Importing…' : 'Import' }}</button>
    </form>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <div v-if="result" role="status">
      <p>
        {{ result.added.toLocaleString() }} added, {{ result.updated.toLocaleString() }} changed,
        {{ result.unchanged.toLocaleString() }} unchanged, {{ result.refused.toLocaleString() }} refused.
      </p>
      <table v-if="result.errors.length">
        <caption v-if="result.refused > result.errors.length">The first {{ result.errors.length }} refused lines</caption>
        <thead><tr><th scope="col">Line</th><th scope="col">Why it was refused</th></tr></thead>
        <tbody>
          <tr v-for="e in result.errors" :key="e.line"><td>{{ e.line }}</td><td>{{ e.reason }}</td></tr>
        </tbody>
      </table>
    </div>
  </aside>
</template>

<style scoped>
.head {
  display: flex;
  justify-content: space-between;
  align-items: center;
}
.head h3 {
  margin: 0;
}
.check {
  display: flex;
  gap: 0.5rem;
  align-items: center;
}
.check input {
  width: auto;
}
table {
  width: 100%;
}
caption {
  text-align: left;
}
.soft {
  color: var(--color-text-muted, #64748b);
  font-size: 0.85rem;
}
</style>
