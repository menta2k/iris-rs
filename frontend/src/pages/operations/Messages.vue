<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { useRoute } from 'vue-router'
import MessageTimeline from '../../components/MessageTimeline.vue'
import PageHeader from '../../components/PageHeader.vue'
import {
  searchMessages,
  statusBadge,
  statusName,
  type Message,
  type MessageSearch,
  type SearchMeta,
} from '../../services/messages'

const DAY_MS = 86_400_000
const PAGE_SIZE = 50

const query = useRoute().query
const given = (key: string): string => {
  const value = query[key]
  return typeof value === 'string' ? value : ''
}
const terms = reactive({
  recipient: given('recipient'),
  sender: given('sender'),
  message_id: given('message_id'),
  days: 7,
})
const messages = ref<Message[] | null>(null)
const meta = ref<SearchMeta | null>(null)
const selected = ref<string | null>(null)
const busy = ref(false)
const problem = ref('')

/** What the shown results belong to, so that paging ignores later edits. */
let searched: MessageSearch = {}

async function load(page: number): Promise<void> {
  busy.value = true
  problem.value = ''
  try {
    const reply = await searchMessages({ ...searched, page, page_size: PAGE_SIZE })
    messages.value = reply.data
    meta.value = reply.meta
  } catch (e: unknown) {
    messages.value = null
    problem.value = e instanceof Error ? e.message : 'Unexpected error'
  } finally {
    busy.value = false
  }
}

function search(): Promise<void> {
  selected.value = null
  const { days, ...words } = terms
  searched = { ...words, from: new Date(Date.now() - days * DAY_MS).toISOString() }
  return load(1)
}

onMounted(() => {
  if (terms.recipient || terms.sender || terms.message_id) void search()
})
</script>

<template>
  <section>
    <PageHeader
      title="Message Search"
      description="Find a message by its recipient, sender or id, and see what happened to it."
    />
    <form class="card search" @submit.prevent="search">
      <label>Recipient <input v-model="terms.recipient" type="text" autocomplete="off" /></label>
      <label>Sender <input v-model="terms.sender" type="text" autocomplete="off" /></label>
      <label>Message id <input v-model="terms.message_id" type="text" autocomplete="off" /></label>
      <label>
        Time
        <select v-model.number="terms.days">
          <option :value="1">Last 24 hours</option>
          <option :value="7">Last 7 days</option>
          <option :value="30">Last 30 days</option>
          <option :value="90">Last 90 days</option>
        </select>
      </label>
      <button type="submit" :disabled="busy">{{ busy ? 'Searching…' : 'Search' }}</button>
    </form>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>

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
            </tr>
          </tbody>
        </table>
        <div v-if="meta && (meta.page > 1 || meta.has_more)" class="pages">
          <button type="button" class="btn-ghost" :disabled="busy || meta.page <= 1" @click="load(meta.page - 1)">
            Newer
          </button>
          <span class="soft">Page {{ meta.page }}</span>
          <button type="button" class="btn-ghost" :disabled="busy || !meta.has_more" @click="load(meta.page + 1)">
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
