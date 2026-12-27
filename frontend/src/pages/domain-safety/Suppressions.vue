<script setup lang="ts">
import { ask } from '../../services/feedback'
import { computed, onMounted, reactive, ref, watch } from 'vue'
import PageHeader from '../../components/PageHeader.vue'
import Pager from '../../components/Pager.vue'
import SuppressionImport from '../../components/SuppressionImport.vue'
import SuppressionLookup from '../../components/SuppressionLookup.vue'
import { ApiError } from '../../services/http'
import {
  addSuppression,
  deleteSuppression,
  exportSuppressions,
  fetchSuppressions,
  sourceName,
  SOURCE_NAMES,
  type Suppression,
  type SuppressionFilter,
  type SuppressionPage,
} from '../../services/suppressions'
import { useAuthStore } from '../../stores/auth'

const DURATIONS = [
  { label: 'For ever', secs: 0 },
  { label: '1 day', secs: 86_400 },
  { label: '7 days', secs: 604_800 },
  { label: '30 days', secs: 2_592_000 },
  { label: '1 year', secs: 31_536_000 },
]
const emptyForm = () => ({ address: '', reason: '', mailclass: '', ttl_secs: 0 })

const auth = useAuthStore()
const writable = computed(() => auth.can('suppression:write'))
const filter = reactive<SuppressionFilter>({ search: new URLSearchParams(location.search).get('search') ?? '', source: '', reason: '', state: '' })
/** What the shown list was asked for; typing changes nothing until "Search". */
const applied = ref<SuppressionFilter>({ ...filter })
const found = ref<SuppressionPage | null>(null)
const page = ref(1)
const pageSize = ref(50)
const error = ref('')
const drawer = ref<'' | 'add' | 'import'>('')
const form = ref(emptyForm())
const formError = ref('')
const busy = ref(false)
const lookup = ref<InstanceType<typeof SuppressionLookup> | null>(null)
let latest = 0

/** A whole address is explained, not only searched. */
const address = computed(() => {
  const text = applied.value.search.trim()
  return /^\S+@[^\s@]+\.[^\s@.]{2,}$/.test(text) ? text : ''
})
const text = (e: unknown, fallback: string): string => (e instanceof ApiError ? e.message : fallback)

async function load(): Promise<void> {
  const mine = ++latest
  try {
    const reply = await fetchSuppressions(applied.value, page.value, pageSize.value)
    if (mine !== latest) return
    found.value = reply
    error.value = ''
  } catch (e: unknown) {
    if (mine === latest) error.value = text(e, 'Could not load the suppressions')
  }
}
function search(): void {
  applied.value = { ...filter, search: filter.search.trim(), reason: filter.reason.trim() }
  if (page.value === 1) void load()
  else page.value = 1
}
function show(entry: Suppression): void {
  filter.search = entry.address
  search()
  window.scrollTo?.({ top: 0 })
}
async function changed(): Promise<void> {
  await Promise.all([load(), lookup.value?.load()])
}
function openAdd(): void {
  form.value = { ...emptyForm(), address: address.value }
  formError.value = ''
  drawer.value = 'add'
}
async function add(): Promise<void> {
  busy.value = true
  formError.value = ''
  try {
    await addSuppression({ ...form.value, ttl_secs: Number(form.value.ttl_secs) })
    drawer.value = ''
    await changed()
  } catch (e: unknown) {
    formError.value = text(e, 'Could not add the address')
  } finally {
    busy.value = false
  }
}
async function remove(entry: Suppression): Promise<void> {
  if (!(await ask(`Remove the suppression of ${entry.address}? Mail to it is accepted again.`, 'Remove suppression'))) return
  try {
    await deleteSuppression(entry.id)
    await changed()
  } catch (e: unknown) {
    error.value = text(e, 'Could not remove the entry')
  }
}
async function save(): Promise<void> {
  busy.value = true
  error.value = ''
  try {
    await exportSuppressions(applied.value)
  } catch (e: unknown) {
    error.value = text(e, 'The export failed')
  } finally {
    busy.value = false
  }
}

watch([page, pageSize], load)
onMounted(load)
</script>

<template>
  <section>
    <PageHeader
      title="Suppressions"
      description="Addresses that get no mail. Enter a whole address to see whether and why it is suppressed."
    >
      <template #actions>
        <button type="button" class="btn-ghost" :disabled="busy || !found?.meta.total" @click="save">Export</button>
        <template v-if="writable">
          <button type="button" class="btn-ghost" @click="drawer = 'import'">Import</button>
          <button type="button" @click="openAdd">Add address</button>
        </template>
      </template>
    </PageHeader>

    <form class="filters" @submit.prevent="search">
      <label>Address <input v-model="filter.search" type="search" placeholder="Whole or part" /></label>
      <label>
        Added by
        <select v-model="filter.source" @change="search">
          <option value="">Anything</option>
          <option v-for="[value, name] in SOURCE_NAMES" :key="value" :value="value">{{ name }}</option>
        </select>
      </label>
      <label>Reason <input v-model="filter.reason" type="search" placeholder="Part of it" /></label>
      <label>
        State
        <select v-model="filter.state" @change="search">
          <option value="">All</option>
          <option value="active">In force</option>
          <option value="expired">Expired</option>
        </select>
      </label>
      <button type="submit">Search</button>
    </form>

    <SuppressionLookup v-if="address" ref="lookup" :address="address" />

    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="!found && !error" class="soft">Loading suppressions…</p>
    <template v-else-if="found">
      <p class="soft">{{ found.meta.total.toLocaleString() }} {{ found.meta.total === 1 ? 'entry' : 'entries' }}</p>
      <div v-if="found.data.length" class="scroll">
        <table class="mobile-records">
          <thead>
            <tr>
              <th scope="col">Address</th>
              <th scope="col">Reason</th>
              <th scope="col">Added by</th>
              <th scope="col">Since</th>
              <th scope="col">Until</th>
              <th v-if="writable" scope="col"><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="e in found.data" :key="e.id" :class="{ soft: !e.active }">
              <td>
                <button type="button" class="link" @click="show(e)">{{ e.address }}</button>
                <span v-if="e.mailclass" class="soft sub">Mail class {{ e.mailclass }}</span>
              </td>
              <td class="reason">{{ e.reason }}</td>
              <td>{{ sourceName(e.source) }}</td>
              <td>{{ new Date(e.created_at).toLocaleDateString() }}</td>
              <td>{{ e.expires_at ? new Date(e.expires_at).toLocaleDateString() : 'For ever' }}{{ e.active ? '' : ' (expired)' }}</td>
              <td v-if="writable">
                <button type="button" class="btn-ghost" :aria-label="`Remove ${e.address}`" @click="remove(e)">Remove</button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <Pager
        v-if="found.meta.total > 25"
        v-model:page="page"
        v-model:page-size="pageSize"
        :total="found.meta.total"
      />
    </template>

    <SuppressionImport v-if="drawer === 'import'" @close="drawer = ''" @changed="changed" />
    <aside
      v-if="drawer === 'add'"
      v-focus-trap="{ onClose: () => (drawer = '') }"
      class="drawer"
      role="dialog"
      aria-modal="true"
      aria-labelledby="add-title"
    >
      <h3 id="add-title">Suppress an address</h3>
      <form @submit.prevent="add">
        <label>Address <input v-model="form.address" type="text" required /></label>
        <label>Reason <input v-model="form.reason" type="text" /></label>
        <label>Mail class <input v-model="form.mailclass" type="text" placeholder="Empty: all" /></label>
        <label>
          How long
          <select v-model="form.ttl_secs">
            <option v-for="d in DURATIONS" :key="d.secs" :value="d.secs">{{ d.label }}</option>
          </select>
        </label>
        <p v-if="formError" class="error" role="alert">{{ formError }}</p>
        <div class="buttons">
          <button type="submit" :disabled="busy">Suppress</button>
          <button type="button" class="btn-ghost" @click="drawer = ''">Cancel</button>
        </div>
      </form>
    </aside>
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
  flex: 0 1 14rem;
  margin: 0;
}
.scroll {
  position: relative; /* keeps the hidden labels inside */
  overflow-x: auto;
}
table {
  width: 100%;
}
.link {
  padding: 0;
  border: 0;
  background: none;
  color: var(--color-primary, #7367f0);
  font: inherit;
  font-weight: 600;
  text-align: left;
  cursor: pointer;
}
.link:hover {
  text-decoration: underline;
}
.sub {
  display: block;
}
.reason {
  min-width: 10rem;
  overflow-wrap: anywhere;
}
.soft {
  color: var(--color-text-muted, #64748b);
  font-size: 0.85rem;
}
</style>
