<script setup lang="ts">
import { onMounted, onUnmounted, reactive, ref } from 'vue'
import { useRoute } from 'vue-router'
import { listMail, streamEvents, type MailFilter, type MailRecord, type StreamState } from '../../services/observe'
import { ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'
import MessageTimeline from '../../components/MessageTimeline.vue'
import Pager from '../../components/Pager.vue'

const route = useRoute()
const rows = ref<MailRecord[]>([])
const selected = ref<MailRecord | null>(null)
const error = ref('')
const state = ref<StreamState>('off')
const labels = {
  off: 'Live off', connecting: 'Connecting…', retrying: 'Retrying…',
  unauthorized: 'Live stopped. Sign in again.', forbidden: 'Live stopped. Mail access denied.',
  live: 'Live', failed: 'Live unavailable. Click to retry.',
}
let generation = 0
let loading = false
let pending = false
let refreshTimer: ReturnType<typeof setTimeout> | undefined

const liveCount = ref(0)
// Dashboard charts drill down here via ?kind=&domain=&recipient= query params.
const qp = (k: string): string => {
  const v = route.query[k]
  return typeof v === 'string' ? v : ''
}
const filter = reactive<MailFilter>({
  kind: qp('kind'),
  domain: qp('domain'),
  recipient: qp('recipient'),
})
/** What the list shows. Live updates must not use what is still being typed. */
let applied: MailFilter = { ...filter }
const page = ref(1)
const pageSize = ref(25)
const total = ref(0)
let stopStream: (() => void) | null = null

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function refresh(): Promise<void> {
  const request = ++generation
  loading = true
  pending = false
  clearTimeout(refreshTimer)
  refreshTimer = undefined
  error.value = ''
  try {
    const clean: MailFilter = {
      kind: applied.kind || undefined,
      domain: applied.domain || undefined,
      recipient: applied.recipient || undefined,
      page: page.value,
      page_size: pageSize.value,
    }
    const reply = await listMail(clean)
    if (request !== generation) return
    rows.value = reply.data
    total.value = reply.meta.total
  } catch (e: unknown) {
    if (request === generation) error.value = messageOf(e)
  } finally {
    if (request === generation) {
      loading = false
      if (pending) queueRefresh()
    }
  }
}

/** Reset to page 1 and reload — used by the filter form and page-size change. */
function search(): void {
  applied = { ...filter }
  page.value = 1
  void refresh()
}

function onPage(p: number): void {
  page.value = p
  void refresh()
}

function onPageSize(n: number): void {
  pageSize.value = n
  page.value = 1
  void refresh()
}

function queueRefresh() {
  pending = true
  if (!loading && refreshTimer === undefined) refreshTimer = setTimeout(refresh, 150)
}

function startLive() {
  stopStream = streamEvents(() => {
    liveCount.value++
    queueRefresh()
  }, next => {
    state.value = next
    if (next === 'live') queueRefresh()
    if (next === 'unauthorized' || next === 'forbidden' || next === 'failed') stopStream = null
  })
}

function stopLive() {
  stopStream?.()
  stopStream = null
  pending = false
  clearTimeout(refreshTimer)
  refreshTimer = undefined
}

function toggleLive() {
  if (stopStream) stopLive()
  else startLive()
}

onMounted(() => {
  void refresh()
  startLive()
})
onUnmounted(() => {
  generation++
  stopLive()
})
</script>

<template>
  <section>
    <PageHeader
      title="Mail Logs"
      description="Delivery, bounce and feedback events as they happen. Click a row for the full record."
    >
      <template #actions>
        <button type="button" :class="state === 'live' ? 'btn-live' : 'btn-ghost'" @click="toggleLive">
          {{ state === 'live' ? `● Live (${liveCount})` : labels[state] }}
        </button>
      </template>
    </PageHeader>

    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <form class="card filters" @submit.prevent="search">
      <input v-model="filter.kind" placeholder="type (Delivery/Bounce/…)" />
      <input v-model="filter.domain" placeholder="domain" />
      <input v-model="filter.recipient" placeholder="recipient" />
      <button type="submit">Filter</button>
    </form>

    <div class="card table-card table-scroll">
      <table>
        <thead>
          <tr>
            <th>Time</th>
            <th>Type</th>
            <th>Recipient</th>
            <th>Domain</th>
            <th>Response</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="r in rows"
            :key="r.id"
            class="row"
            tabindex="0"
            role="button"
            :aria-label="`View ${r.type} record for ${r.recipient ?? 'recipient'}`"
            @click="selected = r"
            @keydown.enter="selected = r"
            @keydown.space.prevent="selected = r"
          >
            <td class="mono">{{ r.occurred_at }}</td>
            <td>{{ r.type }}</td>
            <td>{{ r.recipient ?? '—' }}</td>
            <td>{{ r.domain ?? '—' }}</td>
            <td>{{ r.response ?? '—' }}</td>
          </tr>
          <tr v-if="rows.length === 0">
            <td colspan="5" class="empty">No records.</td>
          </tr>
        </tbody>
      </table>
    </div>

    <Pager
      :page="page"
      :page-size="pageSize"
      :total="total"
      @update:page="onPage"
      @update:page-size="onPageSize"
    />

    <aside
      v-if="selected"
      v-focus-trap="{ onClose: () => (selected = null) }"
      class="drawer"
      role="dialog"
      aria-modal="true"
      :aria-label="`${selected.type} record detail`"
    >
      <button type="button" class="close btn-ghost" aria-label="Close" @click="selected = null">×</button>
      <h3>{{ selected.type }} · {{ selected.kumo_id }}</h3>
      <dl>
        <dt>Recipient</dt><dd>{{ selected.recipient ?? '—' }}</dd>
        <dt>Sender</dt><dd>{{ selected.sender ?? '—' }}</dd>
        <dt>Classification</dt><dd>{{ selected.classification ?? '—' }}</dd>
        <dt>Egress source</dt><dd>{{ selected.egress_source ?? '—' }}</dd>
        <dt>Response</dt><dd>{{ selected.response ?? '—' }}</dd>
        <dt>Diagnostic</dt><dd>{{ selected.diagnostic ?? '—' }}</dd>
        <dt>Next attempt</dt><dd>{{ selected.next_attempt ?? '—' }}</dd>
      </dl>
      <h4>What happened</h4>
      <MessageTimeline :message-id="selected.kumo_id" />
    </aside>
  </section>
</template>

<style scoped>
.filters {
  display: flex;
  gap: 0.5rem;
  margin-bottom: 1rem;
  flex-wrap: wrap;
  align-items: center;
}
.filters input {
  flex: 1;
  min-width: 10rem;
}
.btn-live {
  background: var(--color-success) !important;
}
.btn-live:hover {
  background: #24b364 !important;
}
.table-card {
  padding: 0;
  overflow-y: visible;
}
.table-card :deep(th),
.table-card :deep(td) {
  padding-left: 1.25rem;
}
.mono {
  font-family: var(--font-mono);
  font-size: 0.75rem;
  color: var(--color-ink-soft);
  white-space: nowrap;
}
.empty {
  color: var(--color-ink-faint);
  text-align: center;
}
.row {
  cursor: pointer;
}
.row:hover {
  background: var(--color-canvas);
}
.drawer {
  position: fixed;
  top: 0;
  right: 0;
  width: 26rem;
  max-width: 90vw;
  height: 100%;
  background: var(--color-surface);
  border-left: 1px solid var(--color-line);
  padding: 1.5rem;
  overflow: auto;
  box-shadow: -8px 0 24px rgb(0 0 0 / 0.4);
  z-index: 30;
}
.drawer .close {
  float: right;
  width: 2rem;
  height: 2rem;
  padding: 0;
  font-size: 1.1rem;
  line-height: 1;
}
.drawer h3 {
  margin-top: 0.25rem;
}
</style>
