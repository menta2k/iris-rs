<script setup lang="ts">
import { useViewQuery } from '../../composables/useViewQuery'
import { ask } from '../../services/feedback'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import PageHeader from '../../components/PageHeader.vue'
import Pager from '../../components/Pager.vue'
import QueueDetails from '../../components/QueueDetails.vue'
import QueueMoves from '../../components/QueueMoves.vue'
import { fetchMoves, type QueueMove } from '../../services/queueMoves'
import { ApiError } from '../../services/http'
import { useAuthStore } from '../../stores/auth'
import { fetchQueues, forgetQueueNode, formatSpan, parseQueue, type QueuePage, type QueueStatus } from '../../services/queues'

const REFRESH_MS = 15_000
const STATUS: Record<QueueStatus, string> = {
  active: 'Active',
  suspended: 'Suspended',
  partly_suspended: 'Partly suspended',
}

const auth = useAuthStore()
const found = ref<QueuePage | null>(null)
const search = ref(new URLSearchParams(location.search).get('search') ?? '')
const view = useViewQuery()
const node = ref(view.get('node'))
const page = ref(view.page())
const pageSize = ref(view.size(50))
const error = ref('')
/** Name of the open queue; it stays open when its row changes. */
const open = ref('')
let latest = 0
let timer: ReturnType<typeof setInterval> | undefined

const nodes = computed(() => found.value?.meta.nodes ?? [])
const silent = computed(() => nodes.value.filter((n) => n.stale || n.error))
const selected = ref<QueuePage['data'][number] | null>(null)
/** The open queue can be on another page by now, or empty. */
const current = ref(true)
const moves = ref<QueueMove[]>([])

async function load(): Promise<void> {
  const mine = ++latest
  try {
    const reply = await fetchQueues({
      page: page.value,
      pageSize: pageSize.value,
      search: search.value.trim(),
      node: node.value,
    })
    if (mine !== latest) return
    found.value = reply
    error.value = ''
    void loadMoves()
    const row = reply.data.find((q) => q.name === open.value)
    if (row) selected.value = row
    current.value = !!row
  } catch (e: unknown) {
    if (mine === latest) error.value = e instanceof ApiError ? e.message : 'Could not load the queues'
  }
}

/** The list is of use without them. */
async function loadMoves(): Promise<void> {
  try {
    moves.value = await fetchMoves()
  } catch {
    moves.value = []
  }
}

function show(row: QueuePage['data'][number]): void {
  open.value = row.name
  current.value = true
  selected.value = row
}
function close(): void {
  open.value = ''
  selected.value = null
}
async function forget(nodeId: string): Promise<void> {
  const question = `Forget ${nodeId}? Its queues are not shown any more, and actions do not wait for it. It comes back if it reports again.`
  if (!(await ask(question, 'Forget node'))) return
  try {
    await forgetQueueNode(nodeId)
    if (node.value === nodeId) node.value = ''
    await load()
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'Could not forget the node'
  }
}
function filter(): void {
  view.save({ search: search.value.trim(), node: node.value, page: undefined })
  if (page.value === 1) void load()
  else page.value = 1
}
function growth(n: number | null): string {
  if (n === null) return 'Not known'
  return n > 0 ? `+${n.toLocaleString()}` : n.toLocaleString()
}
function next(at: string | null): string {
  if (!at) return '—'
  return new Date(at).getTime() <= Date.now() ? 'Now' : `In ${formatSpan(at)}`
}

watch([page, pageSize], () => {
  view.save({ page: page.value > 1 ? page.value : undefined, page_size: pageSize.value !== 50 ? pageSize.value : undefined })
  void load()
})
onMounted(() => {
  void load()
  timer = setInterval(() => void load(), REFRESH_MS)
})
onUnmounted(() => clearInterval(timer))
</script>

<template>
  <section>
    <PageHeader
      title="Queues"
      description="Mail that is waiting on every node, by pool and destination. Open a queue to see why it waits, or to suspend, retry, bounce or move its mail to another group."
    />

    <form class="filters" @submit.prevent="filter">
      <label>Queue <input v-model="search" type="search" placeholder="Pool or domain" /></label>
      <label v-if="nodes.length > 1">
        Node
        <select v-model="node" @change="filter">
          <option value="">All nodes</option>
          <option v-for="n in nodes" :key="n.node_id" :value="n.node_id">{{ n.node_id }}</option>
        </select>
      </label>
      <button type="submit">Search</button>
    </form>

    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-for="n in silent" :key="n.node_id" class="warning" role="status">
      {{ n.node_id }}:
      {{ n.seen_at ? `the numbers are from ${new Date(n.seen_at).toLocaleString()}` : 'no numbers yet' }}<template v-if="n.error"> ({{ n.error }})</template>
      <button
        v-if="nodes.length > 1 && n.stale && auth.can('queue:control')"
        type="button"
        class="link"
        @click="forget(n.node_id)"
      >Forget this node</button>
    </p>

    <p v-if="!found && !error" class="soft">Loading queues…</p>
    <p v-else-if="found && !nodes.length" class="soft">No node has reported its queues yet.</p>
    <template v-else-if="found">
      <p class="soft">
        {{ found.meta.messages.toLocaleString() }} messages in
        {{ found.meta.total.toLocaleString() }} queues
      </p>
      <div v-if="found.data.length" class="scroll">
        <table class="mobile-records">
          <thead>
            <tr>
              <th scope="col">Queue</th>
              <th scope="col" class="num">Waiting</th>
              <th scope="col" class="num">Last hour</th>
              <th scope="col">Oldest</th>
              <th scope="col">Next attempt</th>
              <th scope="col">Status</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="q in found.data" :key="q.name">
              <td data-label="Queue">
                <button type="button" class="link" @click="show(q)">{{ parseQueue(q.name).domain || q.name }}</button>
                <span class="soft sub">{{ parseQueue(q.name).tenant || 'No pool' }}<template v-if="parseQueue(q.name).campaign">, campaign {{ parseQueue(q.name).campaign }}</template><template v-if="parseQueue(q.name).routing">, via {{ parseQueue(q.name).routing }}</template></span>
              </td>
              <td data-label="Waiting" class="num">{{ q.messages.toLocaleString() }}</td>
              <td data-label="Last hour" class="num" :class="{ soft: q.growth_1h === null }">{{ growth(q.growth_1h) }}</td>
              <td data-label="Oldest">{{ q.oldest_at ? formatSpan(q.oldest_at) : '—' }}</td>
              <td data-label="Next attempt">{{ q.status === 'suspended' ? '—' : next(q.next_attempt_at) }}</td>
              <td data-label="Status"><span class="state" :class="q.status">{{ STATUS[q.status] }}</span></td>
            </tr>
          </tbody>
        </table>
      </div>
      <p v-else class="soft">Nothing is waiting{{ search || node ? ' that matches' : '' }}.</p>
      <Pager
        v-if="found.meta.total > 25"
        v-model:page="page"
        v-model:page-size="pageSize"
        :total="found.meta.total"
      />
      <QueueMoves :moves="moves" />
    </template>

    <QueueDetails v-if="selected" :key="selected.name" :queue="selected" :nodes="nodes" :filter="node" :current="current" @close="close" @changed="load" />
  </section>
</template>

<style scoped>
.filters {
  display: flex;
  flex-wrap: wrap;
  align-items: end;
  gap: 0.75rem;
  margin-bottom: 1rem;
}
.filters label {
  flex: 0 1 16rem;
  margin: 0;
}
.scroll {
  overflow-x: auto;
}
table {
  width: 100%;
}
.num {
  text-align: right;
  font-variant-numeric: tabular-nums;
}
.link {
  padding: 0;
  border: 0;
  background: none;
  color: var(--color-primary, #7367f0);
  font: inherit;
  font-weight: 600;
  text-align: left;
  white-space: nowrap;
  cursor: pointer;
}
.link:hover {
  text-decoration: underline;
}
.sub {
  display: block;
}
.soft {
  color: var(--color-text-muted, #64748b);
  font-size: 0.85rem;
}
.warning {
  padding: 0.6rem 0.8rem;
  border-left: 3px solid var(--color-warning, #ff9f43);
  background: var(--color-surface-hover, rgba(115, 103, 240, 0.06));
  overflow-wrap: anywhere;
}
th,
td {
  white-space: nowrap;
}
.state {
  white-space: nowrap;
}
.state.suspended,
.state.partly_suspended {
  font-weight: 600;
}
</style>
