<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { createResource, listResource, updateResource } from '../../services/outbound'
import { RESOURCES, type ResourceSpec } from './resources'
import { useAuthStore } from '../../stores/auth'
import { ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'

type Row = Record<string, unknown>

const route = useRoute()
const auth = useAuthStore()
const rows = ref<Row[]>([])
const error = ref('')
const spec = ref<ResourceSpec>(resolveSpec())
const form = reactive<Row>({})
const query = ref('')
const showAdd = ref(false)
/** Row id currently being edited; null means the drawer is in create mode. */
const editingId = ref<string | null>(null)

const canWrite = computed(() => !spec.value.readOnly && auth.can(spec.value.writePermission))
const canEdit = computed(() => Boolean(spec.value.editable) && canWrite.value)
const singular = computed(() => spec.value.title.replace(/s$/, '').toLowerCase())

function openCreate(): void {
  editingId.value = null
  resetForm()
  showAdd.value = true
}

function openEdit(row: Row): void {
  editingId.value = String(row.id ?? '')
  resetForm()
  for (const f of spec.value.fields) {
    // Never pre-fill secrets: a password field stays blank, and an empty value
    // is omitted on submit so the stored secret is left unchanged.
    if (f.type === 'password') continue
    if (row[f.key] !== undefined && row[f.key] !== null) {
      form[f.key] = row[f.key]
    }
  }
  showAdd.value = true
}

function onKey(e: KeyboardEvent): void {
  if (e.key === 'Escape') showAdd.value = false
}
onMounted(() => window.addEventListener('keydown', onKey))
onUnmounted(() => window.removeEventListener('keydown', onKey))

const filteredRows = computed<Row[]>(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) return rows.value
  return rows.value.filter((row) =>
    spec.value.columns.some((c) => display(row[c]).toLowerCase().includes(q)),
  )
})

function resolveSpec(): ResourceSpec {
  const key = String(route.meta.resource ?? '')
  return RESOURCES[key] ?? RESOURCES.vmtas
}

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

function resetForm(): void {
  for (const key of Object.keys(form)) delete form[key]
  for (const f of spec.value.fields) {
    form[f.key] = f.default ?? (f.type === 'number' ? 0 : f.type === 'checkbox' ? false : '')
  }
}

async function refresh(): Promise<void> {
  error.value = ''
  try {
    rows.value = await listResource<Row>(spec.value.path)
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

async function submit(): Promise<void> {
  error.value = ''
  try {
    const body = buildBody()
    if (editingId.value) {
      await updateResource(spec.value.path, editingId.value, body)
    } else {
      await createResource(spec.value.path, body)
    }
    editingId.value = null
    resetForm()
    showAdd.value = false
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

/** Form payload, dropping empty password fields so edits never clear a secret. */
function buildBody(): Row {
  const body: Row = { ...form }
  for (const f of spec.value.fields) {
    if (f.type === 'password' && (body[f.key] === '' || body[f.key] === undefined)) {
      delete body[f.key]
    }
  }
  return body
}

function display(value: unknown): string {
  if (value === null || value === undefined) return '—'
  if (typeof value === 'boolean') return value ? 'yes' : 'no'
  return String(value)
}

onMounted(() => {
  spec.value = resolveSpec()
  resetForm()
  void refresh()
})

// Re-initialize when navigating between resource routes that share this component.
watch(
  () => route.meta.resource,
  () => {
    spec.value = resolveSpec()
    resetForm()
    query.value = ''
    showAdd.value = false
    editingId.value = null
    void refresh()
  },
)
</script>

<template>
  <section>
    <PageHeader :title="spec.title" :description="spec.description">
      <template #actions>
        <button v-if="canWrite" type="button" @click="openCreate">+ New {{ singular }}</button>
      </template>
    </PageHeader>

    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <Teleport to="body">
      <div v-if="canWrite && showAdd" class="drawer-scrim" @click="showAdd = false" />
      <aside
        v-if="canWrite && showAdd"
        class="drawer"
        role="dialog"
        aria-modal="true"
        :aria-label="`${editingId ? 'Edit' : 'New'} ${singular}`"
      >
        <div class="drawer-head">
          <h3>{{ editingId ? 'Edit' : 'New' }} {{ singular }}</h3>
          <button type="button" class="btn-ghost close" aria-label="Close" @click="showAdd = false">
            ✕
          </button>
        </div>
        <form class="drawer-body" @submit.prevent="submit">
          <div class="fields">
            <label v-for="f in spec.fields" :key="f.key" :class="{ inline: f.type === 'checkbox' }">
              <input v-if="f.type === 'checkbox'" v-model="form[f.key]" type="checkbox" />
              <span>{{ f.label }}</span>
              <input v-if="f.type !== 'checkbox'" v-model="form[f.key]" :type="f.type" />
            </label>
          </div>
          <div class="drawer-foot">
            <button type="button" class="btn-ghost" @click="showAdd = false">Cancel</button>
            <button type="submit">{{ editingId ? 'Save' : 'Create' }} {{ singular }}</button>
          </div>
        </form>
      </aside>
    </Teleport>

    <div class="toolbar">
      <input v-model="query" type="search" class="search" :placeholder="`Search ${spec.title.toLowerCase()}…`" />
      <span class="count">{{ filteredRows.length }} of {{ rows.length }}</span>
    </div>

    <div class="card table-card">
      <table>
        <thead>
          <tr>
            <th v-for="c in spec.columns" :key="c">{{ c.replace(/_/g, ' ') }}</th>
            <th v-if="canEdit" class="actions-col" aria-label="Actions"></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(row, i) in filteredRows" :key="i">
            <td v-for="c in spec.columns" :key="c">{{ display(row[c]) }}</td>
            <td v-if="canEdit" class="actions-cell">
              <button type="button" class="btn-ghost small" @click="openEdit(row)">Edit</button>
            </td>
          </tr>
          <tr v-if="rows.length === 0">
            <td :colspan="canEdit ? spec.columns.length + 1 : spec.columns.length" class="empty">
              Nothing here yet.
              <template v-if="canWrite">Use <strong>+ New</strong> above to add the first one.</template>
            </td>
          </tr>
          <tr v-else-if="filteredRows.length === 0">
            <td :colspan="canEdit ? spec.columns.length + 1 : spec.columns.length" class="empty">
              No matches for “{{ query }}”.
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>

<style scoped>
.toolbar {
  display: flex;
  align-items: center;
  gap: 0.75rem;
  margin-bottom: 0.9rem;
}
.search {
  max-width: 20rem;
}
.count {
  font-size: 0.75rem;
  color: var(--color-ink-faint);
  white-space: nowrap;
}
.table-card {
  padding: 0;
  overflow: hidden;
}
.table-card :deep(td),
.table-card :deep(th) {
  padding-left: 1.25rem;
}
.table-card :deep(th:last-child),
.table-card :deep(td:last-child) {
  padding-right: 1.25rem;
}
.empty {
  color: var(--color-ink-faint);
  text-align: center;
}
.actions-col {
  width: 1%;
}
.actions-cell {
  text-align: right;
  white-space: nowrap;
}
.actions-cell .small {
  padding: 0.3rem 0.7rem !important;
  font-size: 0.75rem !important;
}

/* Right-side create/edit drawer (matches the original iris pattern). */
.drawer-scrim {
  position: fixed;
  inset: 0;
  background: rgb(0 0 0 / 0.5);
  z-index: 40;
}
.drawer {
  position: fixed;
  top: 0;
  right: 0;
  height: 100%;
  width: 28rem;
  max-width: 92vw;
  background: var(--color-surface);
  border-left: 1px solid var(--color-line);
  box-shadow: -8px 0 28px rgb(0 0 0 / 0.45);
  z-index: 41;
  display: flex;
  flex-direction: column;
  animation: drawer-in 0.18s ease-out;
}
@keyframes drawer-in {
  from {
    transform: translateX(100%);
  }
  to {
    transform: translateX(0);
  }
}
@media (prefers-reduced-motion: reduce) {
  .drawer {
    animation: none;
  }
}
.drawer-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
  padding: 1.1rem 1.25rem;
  border-bottom: 1px solid var(--color-line);
}
.drawer-head h3 {
  margin: 0;
  text-transform: capitalize;
}
.close {
  padding: 0.3rem 0.55rem !important;
  line-height: 1;
}
.drawer-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
}
.fields {
  flex: 1;
  display: grid;
  gap: 1rem;
  align-content: start;
  padding: 1.25rem;
}
.fields label.inline {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}
.fields label.inline span {
  order: 2;
}
.drawer-foot {
  position: sticky;
  bottom: 0;
  display: flex;
  justify-content: flex-end;
  gap: 0.5rem;
  padding: 1rem 1.25rem;
  background: var(--color-surface);
  border-top: 1px solid var(--color-line);
}
.drawer-foot button {
  text-transform: capitalize;
}
</style>
