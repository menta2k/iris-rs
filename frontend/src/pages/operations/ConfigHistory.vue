<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import ConfigDiff from '../../components/ConfigDiff.vue'
import PageHeader from '../../components/PageHeader.vue'
import Pager from '../../components/Pager.vue'
import RestorePanel from '../../components/RestorePanel.vue'
import {
  compareVersions,
  getVersion,
  listVersions,
  restorePlan,
  restoreVersion,
  summaryText,
  type Comparison,
  type ConfigVersion,
  type RestorePlan,
  type Side,
  type VersionDetails,
} from '../../services/configHistory'
import { ApiError } from '../../services/http'
import { useAuthStore } from '../../stores/auth'

const auth = useAuthStore()
const route = useRoute()
const versions = ref<ConfigVersion[] | null>(null)
const total = ref(0)
const page = ref(1)
const pageSize = ref(25)
const active = ref<VersionDetails | null>(null)

const from = ref<Side | ''>('')
const to = ref<Side>('pending')
const comparison = ref<(Comparison & { title: string }) | null>(null)
const plan = ref<RestorePlan | null>(null)
const restored = ref<number | null>(null)
const busy = ref(false)
const problem = ref('')

const sides = computed<Side[]>(() => ['pending', ...(versions.value ?? []).map((v) => v.version)])
const sideName = (side: Side): string => (side === 'pending' ? 'Saved, not applied' : `v${side}`)

async function attempt(action: () => Promise<void>): Promise<void> {
  problem.value = ''
  busy.value = true
  try {
    await action()
  } catch (e: unknown) {
    problem.value = e instanceof Error ? e.message : 'Unexpected error'
  } finally {
    busy.value = false
  }
}

async function load(): Promise<void> {
  const reply = await listVersions(page.value, pageSize.value)
  versions.value = reply.data
  total.value = reply.meta.total
  const current = reply.data.find((v) => v.active)
  if (current) {
    active.value = await getVersion(current.version)
    if (from.value === '') from.value = current.version
  }
}

async function show(a: Side, b: Side): Promise<void> {
  await attempt(async () => {
    plan.value = null
    comparison.value = null
    const result = await compareVersions(a, b)
    comparison.value = { ...result, title: `${sideName(a)} → ${sideName(b)}` }
  })
}

async function openPlan(version: number): Promise<void> {
  await attempt(async () => {
    comparison.value = null
    restored.value = null
    plan.value = await restorePlan(version)
  })
}

async function restore(): Promise<void> {
  const current = plan.value
  if (!current) return
  await attempt(async () => {
    try {
      await restoreVersion(current.from_version, current.base_revision)
    } catch (e: unknown) {
      const changed = e instanceof ApiError && e.code === 'REVISION_CHANGED'
      if (!changed) throw e
      plan.value = await restorePlan(current.from_version)
      throw new Error(
        'The configuration changed since this list was made, so nothing was restored. The list is up to date now.',
      )
    }
    plan.value = null
    restored.value = current.from_version
  })
}

onMounted(async () => {
  await attempt(load)
  // A link from an incident: what this version changed.
  const wanted = Number(route.query.version)
  if (!problem.value && Number.isInteger(wanted) && wanted > 1) await show(wanted - 1, wanted)
})
watch([page, pageSize], () => attempt(load))
</script>

<template>
  <section>
    <PageHeader
      title="Config History"
      description="Every applied configuration, who applied it and what changed. The latest 200 are kept."
    />
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <div v-if="restored !== null" class="banner banner-ok" role="status">
      <span>
        v{{ restored }} is restored, but not applied.
        <router-link to="/operations/kumo-config">Review and apply it</router-link>
      </span>
    </div>

    <p v-if="versions && !versions.length" class="card">
      Nothing was applied yet. The first version is added when you apply the configuration.
    </p>
    <template v-else-if="versions">
      <form class="card compare" @submit.prevent="from !== '' && show(from, to)">
        <label>
          From
          <select v-model="from">
            <option v-for="s in sides" :key="s" :value="s">{{ sideName(s) }}</option>
          </select>
        </label>
        <label>
          To
          <select v-model="to">
            <option v-for="s in sides" :key="s" :value="s">{{ sideName(s) }}</option>
          </select>
        </label>
        <button type="submit" :disabled="busy || from === '' || from === to">Compare</button>
      </form>

      <section v-if="comparison" class="card" aria-label="Comparison">
        <h3>{{ comparison.title }}</h3>
        <ConfigDiff
          :changes="comparison.changes"
          :policy-diff="comparison.policy_diff"
          :notes="comparison.notes"
        />
      </section>
      <RestorePanel v-if="plan" :plan="plan" :busy="busy" @restore="restore" @cancel="plan = null" />

      <div class="card versions">
        <table>
          <thead>
            <tr>
              <th>Version</th>
              <th>Applied</th>
              <th>Changes</th>
              <th>Note</th>
              <th><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(v, i) in versions" :key="v.version">
              <td>
                v{{ v.version }}
                <span v-if="v.active" class="badge badge-ok">Active</span>
              </td>
              <td>
                {{ new Date(v.created_at).toLocaleString() }}
                <div class="soft">{{ v.author }}</div>
              </td>
              <td>
                {{ summaryText(v.summary) || '—' }}
                <div v-if="v.restored_from" class="soft">Restored from v{{ v.restored_from }}</div>
              </td>
              <td class="note">{{ v.note }}</td>
              <td>
                <div class="actions">
                  <RouterLink v-if="auth.can('routing:read')" :to="{ path: '/tools/simulator', query: { version: v.version } }"
                    :aria-label="`Simulate v${v.version}`">Simulate</RouterLink>
                  <button
                    v-if="versions[i + 1]"
                    type="button"
                    class="btn-ghost"
                    :disabled="busy"
                    :aria-label="`What changed in v${v.version}`"
                    @click="show(versions[i + 1]!.version, v.version)"
                  >
                    What changed
                  </button>
                  <button
                    v-if="auth.can('vmta:write')"
                    type="button"
                    class="btn-ghost"
                    :disabled="busy"
                    :aria-label="`Restore v${v.version}`"
                    @click="openPlan(v.version)"
                  >
                    Restore…
                  </button>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
        <Pager v-model:page="page" v-model:page-size="pageSize" :total="total" />
      </div>

      <section v-if="active?.nodes?.length" class="card" aria-label="Nodes">
        <h3>v{{ active.version }} on the nodes</h3>
        <ul class="nodes">
          <li v-for="n in active.nodes" :key="n.node_id">
            {{ n.node_id }}
            <span :class="['badge', n.adopted ? 'badge-ok' : 'badge-warn']">
              {{ n.adopted ? 'In use' : 'Not yet in use' }}
            </span>
          </li>
        </ul>
      </section>
    </template>
  </section>
</template>

<style scoped>
section > .card,
section > .banner {
  margin-bottom: 1.25rem;
}
.compare {
  display: flex;
  flex-wrap: wrap;
  align-items: end;
  gap: 1rem;
}
.compare label {
  display: grid;
  gap: 0.25rem;
  min-width: 11rem;
  font-size: 0.875rem;
}
.versions {
  position: relative;
  overflow-x: auto;
}
.versions button {
  white-space: nowrap;
}
.soft {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
.note {
  min-width: 8rem;
  max-width: 20rem;
  overflow-wrap: break-word;
  white-space: normal;
}
.actions {
  display: flex;
  justify-content: flex-end;
  gap: 0.5rem;
}
.nodes {
  display: flex;
  flex-wrap: wrap;
  gap: 0.5rem 1.5rem;
  margin: 0;
  padding: 0;
  list-style: none;
}
</style>
