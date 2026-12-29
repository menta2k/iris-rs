<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { fetchDatabaseServers, type AutoSwitch, type DatabaseServer } from '../services/cluster'
import { ApiError } from '../services/http'

/** The primary database and its standbys. Nothing with only one server. `version` changes to reload. */
const props = defineProps<{ version: number }>()

const servers = ref<DatabaseServer[]>([])
const auto = ref<AutoSwitch | null>(null)
const error = ref('')

const ROLES: Record<DatabaseServer['role'], string> = {
  primary: 'Primary',
  unconfirmed: 'Not confirmed',
  standby: 'Standby',
  outdated: 'Outdated',
  foreign: 'Other database',
  unreachable: 'No answer',
}
const BADGES: Record<DatabaseServer['level'], [string, string]> = {
  ok: ['works', 'badge-ok'],
  warning: ['check', 'badge-warn'],
  failed: ['fails', 'badge-bad'],
}
/** Commands are between backticks. */
const parts = (text: string): { text: string; code: boolean }[] =>
  text.split('`').map((t, i) => ({ text: t, code: i % 2 === 1 }))

async function load(): Promise<void> {
  try {
    const found = await fetchDatabaseServers()
    servers.value = found.data
    auto.value = found.auto ?? null
    error.value = ''
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'The state of the database could not be loaded'
  }
}
onMounted(load)
watch(() => props.version, load)
</script>

<template>
  <section v-if="servers.length || error" aria-labelledby="database-servers">
    <h3 id="database-servers" class="title">Database</h3>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="auto" class="auto">
      Automatic switch
      <span :class="['badge', auto.on ? BADGES[auto.level][1] : 'badge-off']">{{ auto.on ? BADGES[auto.level][0] : 'off' }}</span>
      <component :is="part.code ? 'code' : 'span'" v-for="(part, i) in parts(auto.detail)" :key="i">{{ part.text }}</component>
      <span v-if="auto.advice" class="note">
        <component :is="part.code ? 'code' : 'span'" v-for="(part, i) in parts(auto.advice)" :key="i">{{ part.text }}</component>
      </span>
    </p>
    <div v-if="servers.length" class="card table-card">
      <table>
        <thead>
          <tr><th scope="col">Server</th><th scope="col">Role</th><th scope="col">State</th></tr>
        </thead>
        <tbody>
          <tr v-for="s in servers" :key="s.address">
            <th scope="row" class="mono">{{ s.address }}</th>
            <td>{{ ROLES[s.role] }}</td>
            <td>
              <span :class="['badge', BADGES[s.level][1]]">{{ BADGES[s.level][0] }}</span>
              {{ s.detail }}
              <span v-if="s.advice" class="note">
                <component :is="part.code ? 'code' : 'span'" v-for="(part, i) in parts(s.advice)" :key="i">{{ part.text }}</component>
              </span>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>

<style scoped>
section { margin-bottom: 1rem; }
.title { margin: 1.25rem 0 0.6rem; }
.auto { margin: 0 0 0.6rem; overflow-wrap: anywhere; }
.note { display: block; margin-top: 0.25rem; color: var(--color-ink-soft); font-size: 0.8125rem; overflow-wrap: anywhere; }
tbody th { padding: 0.6rem 0.85rem; font-weight: 600; text-align: left; }
tbody tr:not(:last-child) th { border-bottom: 1px solid var(--color-line); }
@media (max-width: 640px) {
  th, td, tbody th { padding-left: 0.4rem; padding-right: 0.4rem; }
}
</style>
