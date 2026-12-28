<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { fetchNodeServices, type NodeService, type NodeServices } from '../services/cluster'
import { ApiError } from '../services/http'

/** Whether KumoMTA, rspamd and kumo-proxy work on every node. `version` changes to reload. */
const props = defineProps<{ version: number }>()

const nodes = ref<NodeServices[]>([])
const error = ref('')

const NAMES: Record<NodeService['service'], string> = {
  kumomta: 'KumoMTA',
  rspamd: 'rspamd',
  kumo_proxy: 'kumo-proxy',
}
const LABELS: Record<NonNullable<NodeService['level']>, [string, string]> = {
  ok: ['works', 'badge-ok'],
  warning: ['check', 'badge-warn'],
  failed: ['fails', 'badge-bad'],
  unknown: ['unknown', 'badge-off'],
}
/** A node that does not report has no entry for some programs. */
function label(s: NodeService | undefined): [string, string] {
  if (!s) return LABELS.unknown
  return s.level ? LABELS[s.level] : ['not used', 'badge-off']
}

/** Only programs that some node reports, for example no proxy without a cluster. */
const columns = computed(() =>
  (Object.keys(NAMES) as NodeService['service'][]).filter((name) => nodes.value.some((n) => find(n, name))),
)
const find = (node: NodeServices, name: string): NodeService | undefined =>
  node.services.find((s) => s.service === name)
const title = (node: NodeServices): string => (node.node_id === 'local' ? 'This server' : node.node_id)
const problems = computed(() =>
  nodes.value.flatMap((node) =>
    node.services
      .filter((s) => s.level && s.level !== 'ok')
      .map((s) => ({ ...s, key: `${node.node_id} ${s.service}`, title: `${title(node)}, ${NAMES[s.service]}` })),
  ),
)
const sentence = (text: string): string => {
  const t = text.charAt(0).toUpperCase() + text.slice(1)
  return /[.!?]$/.test(t) ? t : `${t}.`
}
/** Commands are between backticks. */
const parts = (text: string): { text: string; code: boolean }[] =>
  text.split('`').map((t, i) => ({ text: t, code: i % 2 === 1 }))

async function load(): Promise<void> {
  try {
    nodes.value = await fetchNodeServices()
    error.value = ''
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'The state of the services could not be loaded'
  }
}
onMounted(load)
watch(() => props.version, load)
</script>

<template>
  <section aria-labelledby="node-services">
    <h3 id="node-services" class="title">Services</h3>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-else-if="!nodes.length" class="note">No node has reported yet. This takes up to a minute after the start.</p>
    <div v-if="nodes.length" class="card table-card">
      <table>
        <thead>
          <tr>
            <th scope="col">Node</th>
            <th v-for="name in columns" :key="name" scope="col">{{ NAMES[name] }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="node in nodes" :key="node.node_id">
            <th scope="row" class="mono">{{ title(node) }}</th>
            <td v-for="name in columns" :key="name">
              <span :class="['badge', label(find(node, name))[1]]" :title="find(node, name)?.detail">{{ label(find(node, name))[0] }}</span>
            </td>
          </tr>
        </tbody>
      </table>
      <ul v-if="problems.length" class="problems">
        <li v-for="p in problems" :key="p.key">
          <strong>{{ p.title }}:</strong> {{ sentence(p.detail) }}
          <span v-if="p.advice" class="note">
            <component :is="part.code ? 'code' : 'span'" v-for="(part, i) in parts(sentence(p.advice))" :key="i">{{ part.text }}</component>
          </span>
        </li>
      </ul>
    </div>
  </section>
</template>

<style scoped>
section { margin-bottom: 1rem; }
.title { margin: 1.25rem 0 0.6rem; }
.note { color: var(--color-ink-soft); font-size: 0.8125rem; }
.problems { margin: 0; padding: 0.75rem 0.85rem 0.25rem; list-style: none; font-size: 0.875rem; overflow-wrap: anywhere; }
.problems li { margin-bottom: 0.5rem; }
tbody th { padding: 0.6rem 0.85rem; font-weight: 600; text-align: left; }
tbody tr:not(:last-child) th { border-bottom: 1px solid var(--color-line); }
@media (max-width: 640px) {
  th, td, tbody th { padding-left: 0.4rem; padding-right: 0.4rem; }
}
</style>
