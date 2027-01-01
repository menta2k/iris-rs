<script setup lang="ts">
import { moveNote } from '../../services/queueMoves'
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import { eventMessageId, messageHours, messageRange, messageSince } from '../../services/investigation'
import { messageInvestigationLink } from '../../composables/useMessageViews'
import SavedFilters from '../../components/SavedFilters.vue'
import DataTable from '../../components/DataTable.vue'
import { useAuthStore } from '../../stores/auth'
import { copyText } from '../../services/copyText'
import { useViewQuery } from '../../composables/useViewQuery'
import { useRoute } from 'vue-router'
import { listMail, streamEvents, type MailFilter, type MailRecord, type StreamState } from '../../services/observe'
import { ruleName } from '../../services/messages'
import { ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'
import MessageTimeline from '../../components/MessageTimeline.vue'
import Pager from '../../components/Pager.vue'
import { CAUSE_LABELS, causeLabel } from '../../services/suppressionCauses'

const route = useRoute()
const auth = useAuthStore()
const view = useViewQuery()
const tab = ref('Overview')
const paused = ref(false)
const unseen = ref(0)
const expanded = ref(false)
function stamp(value:string) {
  const d = new Date(value)
  if (Number.isNaN(+d)) return value
  const time = d.toLocaleTimeString(undefined,{hour12:false})
  return d.toDateString()===new Date().toDateString() ? time : d.toLocaleDateString(undefined,{month:'short',day:'numeric'}) + ' · ' + time
}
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
const loading = ref(false)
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
  q: qp('q'), source: qp('source'), classification: qp('classification'),
  rule: qp('rule'), no_rule: qp('no_rule')==='true' ? 'true' : '', cause: qp('cause'),
})
/** What the list shows. Live updates must not use what is still being typed. */
const applied = ref<MailFilter>({ ...filter })
const initialRange = messageRange(route.query)
const hours = ref(initialRange ? String(initialRange) : '')
const appliedHours = ref(hours.value)
const sharedSince = ref(messageSince(route.query, 0, 'events'))
const inspectedMessage = computed(() => selected.value && eventMessageId(selected.value))
const chipNames:Record<string,string> = {q:'Search',rule:'Routing rule',source:'VMTA',cause:'Cause'}
const chips = computed(()=>Object.entries(applied.value).filter(([,v])=>v))
function restore(saved:Record<string,string>) {
  for (const k of Object.keys(filter)) Object.assign(filter,{[k]:saved[k] ?? ''})
  hours.value=saved.hours ?? ''
  search()
}
function clear(key?:string) {
  Object.assign(filter,applied.value)
  hours.value = appliedHours.value
  if (key==='hours' || !key) hours.value=''
  for (const k of Object.keys(filter)) if (!key || key===k) Object.assign(filter,{[k]:''})
  search()
}
const page = ref(view.page())
const pageSize = ref(view.size(25))
const total = ref(0)
let stopStream: (() => void) | null = null

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function refresh(): Promise<void> {
  const request = ++generation
  loading.value = true
  pending = false
  clearTimeout(refreshTimer)
  refreshTimer = undefined
  error.value = ''
  try {
    const clean: MailFilter = {
      ...applied.value,
      since: messageSince({ since: sharedSince.value }, Number(appliedHours.value), 'events'),
      kind: applied.value.kind || undefined,
      domain: applied.value.domain || undefined,
      recipient: applied.value.recipient || undefined,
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
      loading.value = false
      if (pending) queueRefresh()
    }
  }
}

function saveView() {
  view.save({
    ...applied.value, hours: appliedHours.value, since: sharedSince.value,
    page: page.value > 1 ? page.value : undefined, page_size: pageSize.value === 25 ? undefined : pageSize.value,
  })
}

/** Reset to page 1 when submitting new criteria. */
function search(): void {
  applied.value = { ...filter }
  if (appliedHours.value !== hours.value) sharedSince.value = undefined
  appliedHours.value = hours.value
  rows.value = []
  unseen.value = 0
  page.value = 1
  saveView()
  void refresh()
}

function onPage(p: number): void {
  rows.value=[]
  page.value = p
  saveView()
  void refresh()
}

function onPageSize(n: number): void {
  rows.value=[]
  pageSize.value = n
  page.value = 1
  saveView()
  void refresh()
}

function queueRefresh() {
  pending = true
  if (!loading.value && refreshTimer === undefined) refreshTimer = setTimeout(refresh, 150)
}

function startLive() {
  stopStream = streamEvents(() => {
    liveCount.value++
    if (paused.value || page.value>1 || selected.value) { unseen.value++; return }
    queueRefresh()
  }, next => {
    state.value = next
    if (next === 'live' && !paused.value && page.value === 1 && !selected.value) queueRefresh()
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

function catchUp() {
  paused.value=false
  unseen.value=0
  page.value=1
  saveView()
  void refresh()
}
function pause() {
  paused.value=true
  pending=false
  clearTimeout(refreshTimer)
  refreshTimer=undefined
}
function toggleLive() {
  paused.value=false
  unseen.value=0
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
      description="What happens to mail, as it happens: delivered, bounced, rejected, expired, and each attempt the other server put off (TransientFailure). Attempts are listed only while Record message details is on. Click a row for the full record."
    >
      <template #actions>
        <button v-if="state==='live'" class="btn-ghost" @click="paused ? catchUp() : pause()">{{ paused ? 'Resume' : 'Pause' }}</button>
        <button type="button" :class="state === 'live' ? 'btn-live' : 'btn-ghost'" @click="toggleLive">
          {{ paused && state==='live' ? 'Paused' : state === 'live' ? `● Live (${liveCount})` : labels[state] }}
        </button>
      </template>
    </PageHeader>

    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <form class="card filters" @submit.prevent="search">
      <label>Event type<input v-model="filter.kind" list="event-types" placeholder="All types" /></label>
      <datalist id="event-types"><option v-for="k in ['Delivery','Bounce','TransientFailure','Rejection','Expiration','Reception','AdminRebind']" :key="k">{{k}}</option></datalist>
      <label>Domain<input v-model="filter.domain" placeholder="Any domain" /></label>
      <label class="wide">Search<input v-model="filter.q" placeholder="Sender, recipient, message ID, response…" /></label>
      <label>Time range<select v-model="hours"><option value="">All time</option><option v-for="h in messageHours" :key="h" :value="String(h)">{{ h>24 ? h/24+' days' : h+'h' }}</option></select></label>
      <template v-if="expanded">
        <label>Recipient<input v-model="filter.recipient" placeholder="Exact address" /></label>
        <label>VMTA<input v-model="filter.source" placeholder="Source name" /></label>
        <label>Classification<input v-model="filter.classification" /></label>
        <label>Cause<select v-model="filter.cause"><option value="">Any cause</option><option v-for="(name, value) in CAUSE_LABELS" :key="value" :value="value">{{ name }}</option></select></label>
        <label>Routing rule<input v-model="filter.rule" placeholder="Exact name" :disabled="filter.no_rule==='true'" /></label>
        <label class="check"><input v-model="filter.no_rule" type="checkbox" true-value="true" false-value="" /> No rule matched</label>
      </template>
      <button type="button" class="btn-ghost" :aria-expanded="expanded" @click="expanded=!expanded">{{ expanded ? 'Fewer filters' : 'More filters' }}</button>
      <button type="submit">Filter</button>
    </form>
    <div class="chips">
      <button v-for="[key,v] in chips" :key="key" class="btn-ghost" @click="clear(key)">{{ key==='no_rule' ? 'No rule matched' : (chipNames[key] ?? key)+' · '+(key==='cause' ? causeLabel(String(v)) : v) }} ×</button>
      <button v-if="appliedHours" class="btn-ghost" @click="clear('hours')">{{appliedHours}}h ×</button>
      <button v-if="chips.length || appliedHours" class="btn-ghost" @click="clear()">Clear all</button>
      <button v-if="unseen" @click="catchUp">{{unseen}} new {{ unseen === 1 ? 'event' : 'events' }} · Show latest</button>
    </div>
    <SavedFilters scope="mail" :filters="{...Object.fromEntries(chips),hours:appliedHours}" @apply="restore" />
    <DataTable name="Mail logs" :rows="rows" :columns="['occurred_at','type','recipient','domain','routing_rule','response']"
      :value="(r,key)=>key==='routing_rule' ? ruleName(r.routing_rule) : String(r[key as keyof MailRecord] ?? '—')"
      :labels="{occurred_at:'Time'}" paged interactive exportable actions :loading="loading" :error="error"
      :describe="r=>'View '+r.type+' record for '+r.recipient" @open="r=>{selected=r;tab='Overview'}">
      <template #occurred_at="{text}"><time class="mono" :title="text">{{stamp(text)}}</time></template>
      <template #type="{text}"><span class="badge" :class="text==='Delivery' ? 'badge-ok' : text==='Bounce'||text==='Expiration' ? 'badge-bad':'badge-warn'">{{ text }}</span></template>
      <template #response="{text,row}"><span class="response" :title="text">{{ moveNote(text) ?? text }}</span><span v-if="causeLabel(row.cause)" class="cause">{{ causeLabel(row.cause) }}</span></template>
      <template #actions="{row}">
        <RouterLink v-if="eventMessageId(row)" :to="messageInvestigationLink(eventMessageId(row)!)"
          :data-return-focus="'event-' + row.id" @click.stop>Investigate</RouterLink>
      </template>
    </DataTable>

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
      <div class="chips"><button v-for="t in ['Overview','Timeline','SMTP response','Record']" :key="t" :aria-pressed="tab===t" :class="{'btn-ghost':tab!==t}" @click="tab=t">{{ t }}</button></div>
      <template v-if="tab==='Overview'">
      <dl>
        <dt>Occurred</dt><dd>{{selected.occurred_at}}</dd>
        <dt>Recipient</dt><dd>{{ selected.recipient ?? '—' }}</dd>
        <dt>Sender</dt><dd>{{ selected.sender ?? '—' }}</dd>
        <dt>Classification</dt><dd>{{ selected.classification ?? '—' }}</dd>
        <dt>Routing rule</dt><dd>{{ ruleName(selected.routing_rule) }}</dd>
        <dt>Egress source</dt><dd>{{ selected.egress_source ?? '—' }}</dd>
        <dt>Response</dt><dd>{{ selected.response ?? '—' }}</dd>
        <dt>Cause</dt><dd>{{ causeLabel(selected.cause) || '—' }}</dd>
        <dt>Diagnostic</dt><dd>{{ selected.diagnostic ?? '—' }}</dd>
        <dt>Next attempt</dt><dd>{{ selected.next_attempt ?? '—' }}</dd>
      </dl>
      <div class="chips">
        <button class="btn-ghost" @click="copyText(selected.kumo_id)">Copy message ID</button>
        <button v-if="selected.recipient" class="btn-ghost" @click="copyText(selected.recipient)">Copy recipient</button>
        <button v-if="selected.sender" class="btn-ghost" @click="copyText(selected.sender)">Copy sender</button>
      </div>
      <div class="chips">
        <router-link v-if="inspectedMessage" :to="messageInvestigationLink(inspectedMessage)" :data-return-focus="'event-' + selected.id">Investigate message</router-link>
        <router-link v-if="auth.can('queue:read') && selected.domain" :to="{path:'/operations/queues',query:{search:selected.domain}}">Related queues</router-link>
        <router-link v-if="auth.can('suppression:read') && selected.recipient" :to="{path:'/domain-safety/suppressions',query:{search:selected.recipient}}">Suppressions</router-link>
        <router-link v-if="auth.can('dkim:read')" to="/domain-safety/health">Domain health</router-link>
      </div>
      </template>
      <pre v-else-if="tab==='SMTP response'">{{selected.response ?? 'No response recorded.'}}
{{selected.diagnostic}}</pre>
      <pre v-else-if="tab==='Record'">{{JSON.stringify(selected,null,2)}}</pre>
      <template v-else>
        <MessageTimeline v-if="inspectedMessage" :message-id="inspectedMessage" />
        <p v-else>This event has no recorded message ID. The SMTP response and raw record are available here.</p>
      </template>
    </aside>
  </section>
</template>

<style scoped>
.filters,.chips {display:flex;flex-wrap:wrap;gap:.75rem;align-items:end;margin-bottom:1rem}
.filters label {flex:1 1 8rem;min-width:0}
.filters .wide {flex:2 1 16rem}
.filters .check {display:flex;align-items:center;gap:.5rem}
.filters .check input {width:auto}
.chips {margin-top:1rem;align-items:center;font-size:.875rem}
.chips button {overflow-wrap:anywhere;max-width:100%}
.btn-live {background:var(--color-success)!important;color:var(--color-canvas)!important}
.response {display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.cause {display:block;color:var(--color-text-muted,#64748b);font-size:0.8125rem}
.drawer {width:34rem;overflow-wrap:anywhere}
.close {float:right}
pre {white-space:pre-wrap}
time {white-space:nowrap}
</style>
