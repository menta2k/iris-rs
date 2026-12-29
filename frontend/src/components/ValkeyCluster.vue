<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { fetchValkeyMembers, type ValkeyMembers } from '../services/cluster'
import { ApiError } from '../services/http'
import { BADGES, parts } from '../services/levels'

/** The members of the Valkey cluster. Nothing with a single Valkey. `version` changes to reload. */
const props = defineProps<{ version: number }>()

const found = ref<ValkeyMembers>({ data: [], state: null })
const error = ref('')

async function load(): Promise<void> {
  try {
    found.value = await fetchValkeyMembers()
    error.value = ''
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'The state of Valkey could not be loaded'
  }
}
onMounted(load)
watch(() => props.version, load)
</script>

<template>
  <section v-if="found.state || error" aria-labelledby="valkey-cluster">
    <h3 id="valkey-cluster" class="title">Valkey</h3>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="found.state" class="whole">
      Cluster
      <span :class="['badge', BADGES[found.state.level][1]]">{{ BADGES[found.state.level][0] }}</span>
      {{ found.state.detail }}
      <span v-if="found.state.advice" class="note">
        <component :is="part.code ? 'code' : 'span'" v-for="(part, i) in parts(found.state.advice)" :key="i">{{ part.text }}</component>
      </span>
    </p>
    <div v-if="found.data.length" class="card table-card">
      <table>
        <thead>
          <tr><th scope="col">Member</th><th scope="col">Role</th><th scope="col">State</th></tr>
        </thead>
        <tbody>
          <tr v-for="m in found.data" :key="m.address">
            <th scope="row" class="mono">{{ m.address }}</th>
            <td>
              <template v-if="m.role === 'main'">Main</template>
              <template v-else>Copy of <span class="mono">{{ m.copy_of || 'unknown' }}</span></template>
            </td>
            <td>
              <span :class="['badge', BADGES[m.level][1]]">{{ BADGES[m.level][0] }}</span>
              {{ m.detail }}
              <span v-if="m.advice" class="note">{{ m.advice }}</span>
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
.whole { margin: 0 0 0.6rem; overflow-wrap: anywhere; }
.note { display: block; margin-top: 0.25rem; color: var(--color-ink-soft); font-size: 0.8125rem; overflow-wrap: anywhere; }
tbody th { padding: 0.6rem 0.85rem; font-weight: 600; text-align: left; }
tbody tr:not(:last-child) th { border-bottom: 1px solid var(--color-line); }
@media (max-width: 640px) {
  th, td, tbody th { padding-left: 0.4rem; padding-right: 0.4rem; }
  .mono { overflow-wrap: anywhere; }
}
</style>
