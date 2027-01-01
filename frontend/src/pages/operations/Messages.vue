<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { messageInvestigationLink } from '../../composables/useMessageViews'
import MessageTimeline from '../../components/MessageTimeline.vue'
import PageHeader from '../../components/PageHeader.vue'
import { getFilterValues, messageHours, messageRange, messageSince, type FilterValues } from '../../services/investigation'
import {
  searchMessages,
  statusBadge,
  statusName,
  type Message,
  type MessageSearch,
  type SearchMeta,
} from '../../services/messages'

const PAGE_SIZE = 50

const query = useRoute().query
const given = (key: string): string => {
  const value = query[key]
  return typeof value === 'string' ? value : ''
}
const initialHours = messageRange(query) || 168
const terms = reactive({
  recipient: given('recipient'),
  sender: given('sender'),
  message_id: given('message_id'),
  hours: initialHours,
})
/** How a message was handled (spec 041). Text, so that an empty field is no filter. */
const FILTERS = [
  'submitted_by',
  'source_address',
  'vmta',
  'group',
  'provider',
  'node',
  'response_code',
  'attempts_min',
  'attempts_max',
  'config_version',
] as const
const filters = reactive(
  Object.fromEntries(FILTERS.map((name) => [name, given(name)])) as Record<(typeof FILTERS)[number], string>,
)
const filtered = (): boolean => FILTERS.some((name) => String(filters[name]).trim() !== '')
const showFilters = ref(filtered())
const choices = ref<FilterValues | null>(null)
const router = useRouter()
const messages = ref<Message[] | null>(null)
const meta = ref<SearchMeta | null>(null)
const selected = ref<string | null>(null)
const busy = ref(false)
const problem = ref('')

/** What the shown results belong to, so that paging ignores later edits. */
let searched: MessageSearch = {}
let request = 0

function turn(page: number) {
  void router?.replace({ query: { ...router.currentRoute.value.query, page: page > 1 ? String(page) : undefined } })
  return load(page)
}
async function load(page: number): Promise<void> {
  const turn = ++request
  busy.value = true
  problem.value = ''
  try {
    const reply = await searchMessages({ ...searched, page, page_size: PAGE_SIZE })
    if (turn !== request) return
    messages.value = reply.data
    meta.value = reply.meta
  } catch (e: unknown) {
    if (turn !== request) return
    messages.value = null
    problem.value = e instanceof Error ? e.message : 'Unexpected error'
  } finally {
    if (turn === request) busy.value = false
  }
}

function search(onPage = 1, incoming = false): Promise<void> {
  selected.value = null
  const { hours, ...words } = terms
  const given = Object.fromEntries(
    Object.entries({ ...words, ...filters })
      .map(([name, value]) => [name, String(value).trim()])
      .filter(([, value]) => value !== ''),
  )
  const now = Date.now()
  const from = messageSince(incoming ? query : {}, hours, 'search', now)
  searched = { ...given, from, to: new Date(now).toISOString() }
  if (!incoming) {
    void router?.replace({ query: { ...given, hours: String(hours), since: from } })
  }
  return load(onPage)
}

onMounted(() => {
  if (terms.recipient || terms.sender || terms.message_id || filtered()) {
    const page = given('page')
    void search(/^[1-9]\d{0,6}$/.test(page) ? Number(page) : 1, true)
  }
  // Only suggestions: every filter also takes what is typed.
  getFilterValues()
    .then((values) => (choices.value = values))
    .catch(() => (choices.value = null))
})
</script>

<template>
  <section>
    <PageHeader
      title="Message Search"
      description="Find a message by its recipient, sender or id, and see what happened to it."
    />
    <form class="card search" @submit.prevent="search()">
      <label>Recipient <input v-model="terms.recipient" type="text" autocomplete="off" /></label>
      <label>Sender <input v-model="terms.sender" type="text" autocomplete="off" /></label>
      <label>Message id <input v-model="terms.message_id" type="text" autocomplete="off" /></label>
      <label>
        Time
        <select v-model.number="terms.hours">
          <option v-for="h in messageHours" :key="h" :value="h">
            Last {{ h > 24 ? h / 24 + ' days' : h + (h === 1 ? ' hour' : ' hours') }}
          </option>
        </select>
      </label>
      <button type="submit" :disabled="busy">{{ busy ? 'Searching…' : 'Search' }}</button>
      <button type="button" class="btn-ghost" :aria-expanded="showFilters" @click="showFilters = !showFilters">
        {{ showFilters ? 'Fewer filters' : 'More filters' }}
      </button>
      <fieldset v-if="showFilters" class="more" data-filters>
        <legend>How it was handled</legend>
        <label>SMTP login <input v-model="filters.submitted_by" type="text" autocomplete="off" /></label>
        <label>Sending IP <input v-model="filters.source_address" type="text" autocomplete="off" /></label>
        <label>
          VMTA <input v-model="filters.vmta" type="text" list="choices-vmta" autocomplete="off" />
        </label>
        <label>
          Group <input v-model="filters.group" type="text" list="choices-group" autocomplete="off" />
        </label>
        <label>
          Provider
          <select v-model="filters.provider">
            <option value="">Any</option>
            <option v-for="p in choices?.providers ?? []" :key="p" :value="p">{{ p }}</option>
          </select>
        </label>
        <label>
          Cluster node <input v-model="filters.node" type="text" list="choices-node" autocomplete="off" />
        </label>
        <label>
          SMTP response code
          <input v-model="filters.response_code" type="text" placeholder="421 or 4xx" autocomplete="off" />
        </label>
        <label>Attempts, at least <input v-model="filters.attempts_min" type="number" min="1" /></label>
        <label>Attempts, at most <input v-model="filters.attempts_max" type="number" min="1" /></label>
        <label>
          Configuration version
          <input v-model="filters.config_version" type="number" min="1" list="choices-version" />
        </label>
        <datalist id="choices-vmta"><option v-for="v in choices?.vmtas ?? []" :key="v" :value="v" /></datalist>
        <datalist id="choices-group"><option v-for="g in choices?.groups ?? []" :key="g" :value="g" /></datalist>
        <datalist id="choices-node"><option v-for="n in choices?.nodes ?? []" :key="n" :value="n" /></datalist>
        <datalist id="choices-version">
          <option v-for="v in choices?.config_versions ?? []" :key="v" :value="v" />
        </datalist>
      </fieldset>
    </form>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>

    <p v-if="messages && meta?.needs_facts" class="soft facts" data-notice="facts">
      <template v-if="meta.facts_since">
        Some of these filters use facts that are recorded since
        {{ new Date(meta.facts_since).toLocaleString() }}; older messages are not found by them.
      </template>
      <template v-else>
        Some of these filters use facts that no message has yet. Switch on “Record how messages were
        handled” in Global Settings and use Apply config.
      </template>
    </p>
    <div v-if="messages" class="card results">
      <p v-if="!messages.length">
        No message found. Addresses must be complete, and messages that are still waiting are only
        found if receptions are recorded.
      </p>
      <template v-else>
        <p v-if="meta?.truncated" class="soft">
          Many messages match, so only the newest are listed. Choose a shorter time to see others.
        </p>
        <table class="mobile-records">
          <thead>
            <tr>
              <th>Last event</th>
              <th>Status</th>
              <th>Recipient</th>
              <th>Sender</th>
              <th>Answer</th>
              <th><span class="sr-only">Details</span></th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="m in messages" :key="m.message_id">
              <td data-label="Last event" class="nowrap">
                <button type="button" class="link" @click="selected = m.message_id">
                  {{ new Date(m.last_event_at).toLocaleString() }}
                </button>
              </td>
              <td data-label="Status">
                <span :class="['badge', statusBadge(m.status)]">{{ statusName(m.status) }}</span>
                <div v-if="m.attempts && m.attempts > 1" class="soft">
                  {{ m.attempts }} attempts
                </div>
              </td>
              <td data-label="Recipient" class="address">{{ m.recipient ?? '—' }}</td>
              <td data-label="Sender" class="address">{{ m.sender || '—' }}</td>
              <td data-label="Answer" class="answer">{{ m.response ?? '—' }}</td>
              <td data-label="Details">
                <RouterLink :to="messageInvestigationLink(m.message_id)" :data-return-focus="'message-' + m.message_id">Investigate</RouterLink>
              </td>
            </tr>
          </tbody>
        </table>
        <div v-if="meta && (meta.page > 1 || meta.has_more)" class="pages">
          <button type="button" class="btn-ghost" :disabled="busy || meta.page <= 1" @click="turn(meta.page - 1)">
            Newer
          </button>
          <span class="soft">Page {{ meta.page }}</span>
          <button type="button" class="btn-ghost" :disabled="busy || !meta.has_more" @click="turn(meta.page + 1)">
            Older
          </button>
        </div>
      </template>
    </div>

    <aside
      v-if="selected"
      v-focus-trap="{ onClose: () => (selected = null) }"
      class="drawer"
      role="dialog"
      aria-modal="true"
      aria-label="Message timeline"
    >
      <button type="button" class="close btn-ghost" aria-label="Close" @click="selected = null">×</button>
      <h3>Message</h3>
      <p class="soft id">{{ selected }}</p>
      <MessageTimeline :message-id="selected" />
    </aside>
  </section>
</template>

<style scoped>
.search {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(11rem, 1fr));
  align-items: end;
  gap: 1rem;
  margin-bottom: 1.25rem;
}
.search label {
  display: grid;
  gap: 0.25rem;
  font-size: 0.875rem;
}
.more {
  display: grid;
  grid-column: 1 / -1;
  grid-template-columns: repeat(auto-fit, minmax(11rem, 1fr));
  gap: 1rem;
  padding: 1rem;
  border: 1px solid var(--color-line);
  border-radius: 0.5rem;
}
.more legend {
  padding: 0 0.4rem;
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
.facts {
  margin-bottom: 0.75rem;
}
.results {
  overflow-x: auto;
}
.soft {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
.nowrap {
  white-space: nowrap;
}
.address,
.answer {
  overflow-wrap: anywhere;
  white-space: normal;
}
.address {
  min-width: 10rem;
}
.answer {
  min-width: 14rem;
  font-size: 0.8125rem;
}
.link {
  padding: 0;
  border: 0;
  background: none !important;
  color: var(--color-brand-300);
  font-weight: 500;
  text-decoration: underline;
}
.pages {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 0.75rem;
  margin-top: 1rem;
}
.drawer {
  position: fixed;
  z-index: 30;
  top: 0;
  right: 0;
  width: 32rem;
  max-width: 95vw;
  height: 100%;
  padding: 1.5rem;
  overflow: auto;
  border-left: 1px solid var(--color-line);
  background: var(--color-surface);
  box-shadow: -8px 0 24px rgb(0 0 0 / 0.4);
}
.close {
  float: right;
  width: 2rem;
  height: 2rem;
  padding: 0;
  font-size: 1.1rem;
  line-height: 1;
}
.id {
  margin-bottom: 0.75rem;
  font-family: var(--font-mono);
  overflow-wrap: anywhere;
}
</style>
