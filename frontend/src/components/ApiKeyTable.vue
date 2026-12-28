<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { listApiKeys, revokeApiKey, type ApiKey } from '../services/apiKeys'
import { ask, notify } from '../services/feedback'
import DataTable from './DataTable.vue'

/** Without `user`, the own keys. */
const props = defineProps<{ user?: string; readonly?: boolean }>()
const keys = ref<ApiKey[]>([])
const error = ref('')
const loading = ref(true)
const busy = ref(false)

const messageOf = (e: unknown) => (e instanceof Error ? e.message : 'Unexpected error')
const when = (at: string | null, none: string) => (at ? new Date(at).toLocaleString() : none)

async function load() {
  try {
    keys.value = await listApiKeys(props.user)
    error.value = ''
  } catch (e) {
    error.value = messageOf(e)
  } finally {
    loading.value = false
  }
}

async function revoke(key: ApiKey) {
  if (busy.value || !(await ask(`Revoke the API key "${key.name}"? Programs that use it stop working at once.`, 'Revoke'))) return
  busy.value = true
  try {
    await revokeApiKey(key.id, props.user)
    notify('API key revoked')
    await load()
  } catch (e) {
    error.value = messageOf(e)
  } finally {
    busy.value = false
  }
}

onMounted(load)
defineExpose({ load })
</script>

<template>
  <DataTable name="API keys" :rows="keys" :columns="['name', 'hint', 'last_used_at', 'expires_at', 'created_at']"
    :labels="{ hint: 'Starts with', last_used_at: 'Last used', expires_at: 'Expires', created_at: 'Created' }"
    :actions="!readonly" :error="error" :loading="loading" empty="No API keys.">
    <template #hint="{ row }"><code>{{ row.hint }}…</code></template>
    <template #last_used_at="{ row }">{{ when(row.last_used_at, 'Never') }}</template>
    <template #expires_at="{ row }">
      <span v-if="row.expired" class="badge badge-off">Expired</span>
      <template v-else>{{ when(row.expires_at, 'Never') }}</template>
    </template>
    <template #created_at="{ row }">{{ when(row.created_at, '') }}</template>
    <template #actions="{ row }">
      <button type="button" class="btn-ghost small" :disabled="busy" :aria-label="`Revoke ${row.name}`" @click="revoke(row)">Revoke</button>
    </template>
  </DataTable>
</template>

<style scoped>
button { white-space: nowrap; }
</style>
