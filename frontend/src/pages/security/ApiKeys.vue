<script setup lang="ts">
import { ref } from 'vue'
import ApiKeyTable from '../../components/ApiKeyTable.vue'
import PageHeader from '../../components/PageHeader.vue'
import { createApiKey } from '../../services/apiKeys'
import { copyText } from '../../services/copyText'

const LIFETIMES = [
  { label: '30 days', days: 30 },
  { label: '90 days', days: 90 },
  { label: '1 year', days: 365 },
  { label: 'Never', days: null },
]
const table = ref<InstanceType<typeof ApiKeyTable>>()
const adding = ref(false)
const name = ref('')
const days = ref<number | null>(90)
const busy = ref(false)
const error = ref('')
const made = ref<{ name: string; key: string } | null>(null)
const example = `curl -H "Authorization: Bearer $IRIS_API_KEY" ${location.origin}/api/v1/auth/me`

async function create() {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    const { name: called, key } = await createApiKey(name.value, days.value)
    made.value = { name: called, key }
    adding.value = false
    name.value = ''
    await table.value?.load()
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Unexpected error'
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <section>
    <PageHeader title="API Keys" description="Let scripts and programs use Iris as you, without your password or MFA code. A key can always do exactly what you can do at that moment.">
      <template #actions><button type="button" :aria-expanded="adding" @click="adding = !adding">{{ adding ? 'Cancel' : '+ New API key' }}</button></template>
    </PageHeader>
    <form v-if="adding" class="card new" @submit.prevent="create">
      <label>Name<input v-model="name" maxlength="100" placeholder="What is it for?" autocomplete="off" required /></label>
      <label>Expires after<select v-model="days">
        <option v-for="l in LIFETIMES" :key="l.label" :value="l.days">{{ l.label }}</option>
      </select></label>
      <button type="submit" :disabled="busy">Create</button>
    </form>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <div v-if="made" class="card made" role="status">
      <h3>Copy the key "{{ made.name }}" now</h3>
      <p>It is not shown again. Keep it as safe as your password.</p>
      <div class="value">
        <code>{{ made.key }}</code>
        <button type="button" @click="copyText(made.key)">Copy</button>
        <button type="button" class="btn-ghost" @click="made = null">Done</button>
      </div>
      <p>Try it, with the key in <code>IRIS_API_KEY</code>:</p>
      <pre>{{ example }}</pre>
    </div>
    <ApiKeyTable ref="table" />
  </section>
</template>

<style scoped>
.card { margin-bottom: 1rem; }
.new, .value { display: flex; flex-wrap: wrap; gap: 1rem; align-items: end; }
.new label { flex: 1 1 12rem; }
.value { align-items: center; margin: .75rem 0; }
.made code { overflow-wrap: anywhere; }
.made pre { overflow-x: auto; }
</style>
