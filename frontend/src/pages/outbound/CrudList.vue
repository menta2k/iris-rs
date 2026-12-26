<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import {
  createResource,
  deleteResource,
  listResource,
  runResourceAction,
  updateResource,
  upsertResource,
} from '../../services/outbound'
import { RESOURCES, type FieldSpec, type ResourceSpec, type SelectOption } from './resources'
import { useAuthStore } from '../../stores/auth'
import { ApiError, apiFetch } from '../../services/http'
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

/** Per-field validation messages, keyed by field key. */
const fieldErrors = reactive<Record<string, string>>({})
const summaryRef = ref<HTMLElement | null>(null)
const fieldsWithErrors = computed(() => visibleFields.value.filter((f) => fieldErrors[f.key]))

function clearFieldErrors(): void {
  for (const k of Object.keys(fieldErrors)) delete fieldErrors[k]
}

/** Validate one field; returns an error message or '' when valid. */
function validateField(f: FieldSpec): string {
  if (!isVisible(f)) return ''
  const v = form[f.key]
  if (f.required) {
    if (f.type === 'list') {
      if (!String(v ?? '').split(/[\n,]+/).some((s) => s.trim())) return `${f.label} is required`
    } else if (f.type === 'conditions') {
      if (conditionsOf(f.key).filter((c) => c.header.trim() && c.value.trim()).length === 0) {
        return `${f.label} needs at least one condition`
      }
    } else if (f.type !== 'checkbox' && String(v ?? '').trim() === '') {
      return `${f.label} is required`
    }
  }
  if (f.type === 'json') {
    const raw = String(v ?? '').trim()
    if (raw !== '') {
      try {
        JSON.parse(raw)
      } catch {
        return `${f.label}: not valid JSON`
      }
    }
  }
  return ''
}

function onBlurField(f: FieldSpec): void {
  const msg = validateField(f)
  if (msg) fieldErrors[f.key] = msg
  else delete fieldErrors[f.key]
}

/** Validate every visible field; populates fieldErrors and returns validity. */
function validateAll(): boolean {
  clearFieldErrors()
  for (const f of visibleFields.value) {
    const msg = validateField(f)
    if (msg) fieldErrors[f.key] = msg
  }
  return fieldsWithErrors.value.length === 0
}

function focusField(key: string): void {
  document.getElementById(`field-${key}`)?.focus()
}

/** A field is shown unless its `showWhen` guard fails against the current form. */
function isVisible(f: FieldSpec): boolean {
  if (!f.showWhen) return true
  return f.showWhen.equals.includes(String(form[f.showWhen.field] ?? ''))
}

const visibleFields = computed<FieldSpec[]>(() => spec.value.fields.filter(isVisible))

/** Cluster node ids, for `optionsSource: 'cluster-nodes'` selects (spec 008). */
const nodeOptions = ref<SelectOption[]>([])

async function loadNodeOptions(): Promise<void> {
  // Only clustered deployments expose this; a non-cluster node returns 409, in
  // which case the scope/owner selects show only their "none" choice.
  if (!spec.value.fields.some((f) => f.optionsSource === 'cluster-nodes')) {
    nodeOptions.value = []
    return
  }
  try {
    const reply = await apiFetch<{ data: Array<{ node_id: string }> }>('/cluster/nodes')
    nodeOptions.value = reply.data.map((n) => ({ label: n.node_id, value: n.node_id }))
  } catch {
    nodeOptions.value = []
  }
}

/** Resolve a select field's choices, expanding a dynamic `optionsSource`. */
function optionsFor(f: FieldSpec): SelectOption[] {
  if (f.optionsSource === 'cluster-nodes') {
    // Keep a stored node selectable even if the node list could not be loaded.
    const current = String(form[f.key] ?? '')
    const known = !current || nodeOptions.value.some((o) => o.value === current)
    return [
      { label: f.noneLabel ?? '— none —', value: '' },
      ...nodeOptions.value,
      ...(known ? [] : [{ label: current, value: current }]),
    ]
  }
  return f.options ?? []
}

const canWrite = computed(() => !spec.value.readOnly && auth.can(spec.value.writePermission))
const canRunAction = computed(
  () => !!spec.value.action && auth.can(spec.value.action.permission),
)
const actionBusy = ref(false)
/** Transient success note from the header action (cleared on next change). */
const actionNote = ref('')

async function runHeaderAction(): Promise<void> {
  const action = spec.value.action
  if (!action || actionBusy.value) return
  error.value = ''
  actionNote.value = ''
  actionBusy.value = true
  try {
    const result = await runResourceAction(action.path)
    const count = result.policies
    actionNote.value =
      typeof count === 'number' ? `${action.label} complete — ${count} policies applied.` : `${action.label} complete.`
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
  } finally {
    actionBusy.value = false
  }
}
const canEdit = computed(() => Boolean(spec.value.editable) && canWrite.value)
const canDelete = computed(() => Boolean(spec.value.deletable) && canWrite.value)
const canRunRowAction = computed(() => {
  const action = spec.value.rowAction
  return action !== undefined && auth.can(action.permission)
})
const canAct = computed(() => canEdit.value || canDelete.value || canRunRowAction.value)
const singular = computed(
  () => spec.value.singular ?? spec.value.title.replace(/s$/, '').toLowerCase(),
)

function openCreate(): void {
  editingId.value = null
  resetForm()
  showAdd.value = true
}

function openEdit(row: Row): void {
  // Upsert resources are keyed on a natural field, not a URL id.
  const key = spec.value.upsert && spec.value.keyField ? spec.value.keyField : 'id'
  editingId.value = String(row[key] ?? '')
  resetForm()
  for (const f of spec.value.fields) {
    // Never pre-fill secrets: a password field stays blank, and an empty value
    // is omitted on submit so the stored secret is left unchanged.
    if (f.type === 'password') continue
    if (f.type === 'list') {
      form[f.key] = Array.isArray(row[f.key]) ? (row[f.key] as string[]).join('\n') : ''
    } else if (f.type === 'json') {
      const v = row[f.key]
      form[f.key] = v === undefined || v === null ? '' : JSON.stringify(v, null, 2)
    } else if (f.type === 'conditions') {
      form[f.key] = readConditions(row, f.key)
    } else if (row[f.key] !== undefined && row[f.key] !== null) {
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

interface Condition {
  header: string
  value: string
}

/** Read an existing rule's match conditions into editable rows. Falls back to a
 * single row synthesized from a legacy `match_header` + `{equals}` shape. */
function readConditions(row: Row, key: string): Condition[] {
  const mc = row[key]
  if (mc && typeof mc === 'object') {
    const any = (mc as Record<string, unknown>).any
    if (Array.isArray(any)) {
      return any.map((c) => {
        const o = (c ?? {}) as Record<string, unknown>
        return { header: String(o.header ?? ''), value: String(o.value ?? '') }
      })
    }
    const equals = (mc as Record<string, unknown>).equals
    if (typeof equals === 'string' && equals) {
      return [{ header: String(row.match_header ?? 'X-Mail-Class'), value: equals }]
    }
  }
  return []
}

function conditionsOf(key: string): Condition[] {
  const v = form[key]
  return Array.isArray(v) ? (v as Condition[]) : []
}

function addCondition(key: string): void {
  form[key] = [...conditionsOf(key), { header: 'X-Mail-Class', value: '' }]
}

function removeCondition(key: string, i: number): void {
  form[key] = conditionsOf(key).filter((_, idx) => idx !== i)
}

function resetForm(): void {
  clearFieldErrors()
  for (const key of Object.keys(form)) delete form[key]
  for (const f of spec.value.fields) {
    if (f.type === 'conditions') {
      form[f.key] = []
    } else {
      form[f.key] = f.default ?? (f.type === 'number' ? 0 : f.type === 'checkbox' ? false : '')
    }
  }
}

async function removeRow(row: Row): Promise<void> {
  const rid = String(row.id ?? '')
  if (!rid) return
  const label = String(row.address ?? row.name ?? row.domain ?? rid)
  if (!window.confirm(`Delete ${singular.value} “${label}”? This cannot be undone.`)) return
  error.value = ''
  try {
    await deleteResource(spec.value.path, rid)
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

async function runRowAction(row: Row): Promise<void> {
  const action = spec.value.rowAction
  const rid = String(row.id ?? '')
  if (!action || !rid || !window.confirm(action.confirm)) return
  error.value = ''
  try {
    await apiFetch(`${spec.value.path}/${encodeURIComponent(rid)}/${action.suffix}`, {
      method: 'POST',
    })
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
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
  // Client-side validation first: show inline errors + a focusable summary and
  // stop before any request so the user isn't bounced to a bare top error.
  if (!validateAll()) {
    await nextTick()
    summaryRef.value?.focus()
    return
  }
  try {
    const body = buildBody()
    if (spec.value.upsert) {
      // Single endpoint handles both create and edit (keyed on a body field).
      await upsertResource(spec.value.path, body)
    } else if (editingId.value) {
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
    // A field hidden by its showWhen guard is irrelevant to the chosen mode;
    // omit it so the stored rule doesn't carry stale values from another mode.
    if (!isVisible(f)) {
      delete body[f.key]
      continue
    }
    if (f.type === 'password' && (body[f.key] === '' || body[f.key] === undefined)) {
      delete body[f.key]
    } else if (f.type === 'list') {
      // Split the textarea on commas/newlines into a trimmed, non-empty array.
      body[f.key] = String(body[f.key] ?? '')
        .split(/[\n,]+/)
        .map((s) => s.trim())
        .filter((s) => s.length > 0)
    } else if (f.type === 'json') {
      // Parse the textarea into an object; blank is an empty object. A syntax
      // error is reported against the field rather than silently dropped.
      const raw = String(body[f.key] ?? '').trim()
      if (raw === '') {
        body[f.key] = {}
      } else {
        try {
          body[f.key] = JSON.parse(raw)
        } catch {
          throw new Error(`${f.label}: not valid JSON`)
        }
      }
    } else if (f.type === 'conditions') {
      // Wrap the editable rows into the { any: [...] } OR-list, dropping blanks.
      const rows = conditionsOf(f.key)
        .map((c) => ({ header: c.header.trim(), value: c.value.trim() }))
        .filter((c) => c.header && c.value)
      body[f.key] = rows.length > 0 ? { any: rows } : {}
    } else if (f.type === 'number') {
      body[f.key] = Number(body[f.key] ?? 0)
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
  void loadNodeOptions()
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
    actionNote.value = ''
    void refresh()
    void loadNodeOptions()
  },
)
</script>

<template>
  <section>
    <PageHeader :title="spec.title" :description="spec.description">
      <template #actions>
        <button
          v-if="canRunAction"
          type="button"
          class="btn-ghost"
          :disabled="actionBusy"
          @click="runHeaderAction"
        >
          {{ actionBusy ? spec.action!.busyLabel : spec.action!.label }}
        </button>
        <button v-if="canWrite" type="button" @click="openCreate">+ New {{ singular }}</button>
      </template>
    </PageHeader>

    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="actionNote" class="action-note" role="status">{{ actionNote }}</p>

    <Teleport to="body">
      <div v-if="canWrite && showAdd" class="drawer-scrim" @click="showAdd = false" />
      <aside
        v-if="canWrite && showAdd"
        v-focus-trap="{ onClose: () => (showAdd = false) }"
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
          <div
            v-if="fieldsWithErrors.length"
            ref="summaryRef"
            class="form-errors"
            role="alert"
            tabindex="-1"
          >
            <p class="fe-title">Please fix {{ fieldsWithErrors.length }} field(s):</p>
            <ul>
              <li v-for="f in fieldsWithErrors" :key="f.key">
                <a :href="`#field-${f.key}`" @click.prevent="focusField(f.key)">
                  {{ fieldErrors[f.key] }}
                </a>
              </li>
            </ul>
          </div>
          <div class="fields">
            <label v-for="f in visibleFields" :key="f.key" :class="{ inline: f.type === 'checkbox' }">
              <input
                v-if="f.type === 'checkbox'"
                :id="`field-${f.key}`"
                v-model="form[f.key]"
                type="checkbox"
              />
              <span>{{ f.label }}<span v-if="f.required" class="req" aria-hidden="true"> *</span></span>
              <select
                v-if="f.type === 'select'"
                :id="`field-${f.key}`"
                v-model="form[f.key]"
                :disabled="!!editingId && spec.upsert && spec.keyField === f.key"
                :aria-invalid="!!fieldErrors[f.key]"
                :aria-describedby="fieldErrors[f.key] ? `err-${f.key}` : undefined"
                @blur="onBlurField(f)"
              >
                <option v-for="o in optionsFor(f)" :key="o.value" :value="o.value">{{ o.label }}</option>
              </select>
              <textarea
                v-else-if="f.type === 'list'"
                :id="`field-${f.key}`"
                :value="String(form[f.key] ?? '')"
                rows="3"
                :placeholder="f.placeholder"
                :aria-invalid="!!fieldErrors[f.key]"
                :aria-describedby="fieldErrors[f.key] ? `err-${f.key}` : undefined"
                @input="form[f.key] = ($event.target as HTMLTextAreaElement).value"
                @blur="onBlurField(f)"
              ></textarea>
              <textarea
                v-else-if="f.type === 'json'"
                :id="`field-${f.key}`"
                class="mono"
                :value="String(form[f.key] ?? '')"
                rows="7"
                :placeholder="f.placeholder"
                spellcheck="false"
                :aria-invalid="!!fieldErrors[f.key]"
                :aria-describedby="fieldErrors[f.key] ? `err-${f.key}` : undefined"
                @input="form[f.key] = ($event.target as HTMLTextAreaElement).value"
                @blur="onBlurField(f)"
              ></textarea>
              <div v-else-if="f.type === 'conditions'" :id="`field-${f.key}`" tabindex="-1" class="conditions">
                <div v-for="(c, i) in conditionsOf(f.key)" :key="i" class="condition-row">
                  <input v-model="c.header" type="text" placeholder="Header (X-Mail-Class)" @blur="onBlurField(f)" />
                  <input v-model="c.value" type="text" placeholder="Value (bulk)" @blur="onBlurField(f)" />
                  <button
                    type="button"
                    class="btn-ghost small remove"
                    aria-label="Remove condition"
                    @click="removeCondition(f.key, i)"
                  >
                    ✕
                  </button>
                </div>
                <button type="button" class="btn-ghost small add-cond" @click="addCondition(f.key)">
                  + condition
                </button>
              </div>
              <input
                v-else-if="f.type !== 'checkbox'"
                :id="`field-${f.key}`"
                v-model="form[f.key]"
                :type="f.type"
                :placeholder="f.placeholder"
                :aria-invalid="!!fieldErrors[f.key]"
                :aria-describedby="fieldErrors[f.key] ? `err-${f.key}` : undefined"
                @blur="onBlurField(f)"
              />
              <p v-if="fieldErrors[f.key]" :id="`err-${f.key}`" class="field-error">
                {{ fieldErrors[f.key] }}
              </p>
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

    <div class="card table-card table-scroll">
      <table>
        <thead>
          <tr>
            <th v-for="c in spec.columns" :key="c">{{ c.replace(/_/g, ' ') }}</th>
            <th v-if="canAct" class="actions-col" aria-label="Actions"></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(row, i) in filteredRows" :key="i">
            <td v-for="c in spec.columns" :key="c">{{ display(row[c]) }}</td>
            <td v-if="canAct" class="actions-cell">
              <button
                v-if="canEdit"
                type="button"
                class="btn-ghost small"
                @click="openEdit(row)"
              >
                Edit
              </button>
              <button
                v-if="canRunRowAction && !row[spec.rowAction!.doneKey]"
                type="button"
                class="btn-ghost small"
                @click="runRowAction(row)"
              >
                {{ spec.rowAction!.label }}
              </button>
              <button
                v-if="canDelete"
                type="button"
                class="btn-ghost small danger"
                @click="removeRow(row)"
              >
                Delete
              </button>
            </td>
          </tr>
          <tr v-if="rows.length === 0">
            <td :colspan="canAct ? spec.columns.length + 1 : spec.columns.length" class="empty">
              Nothing here yet.
              <template v-if="canWrite">Use <strong>+ New</strong> above to add the first one.</template>
            </td>
          </tr>
          <tr v-else-if="filteredRows.length === 0">
            <td :colspan="canAct ? spec.columns.length + 1 : spec.columns.length" class="empty">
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
  /* Horizontal scroll (via .table-scroll) instead of clipping on narrow
     viewports; keep vertical clipping off so sticky headers/rows aren't cut. */
  overflow-y: visible;
}
.table-card :deep(td),
.table-card :deep(th) {
  padding-left: 1.25rem;
}
.table-card :deep(th:last-child),
.table-card :deep(td:last-child) {
  padding-right: 1.25rem;
}
.action-note {
  margin: 0 0 0.9rem;
  padding: 0.6rem 0.9rem;
  border-radius: 0.5rem;
  background: var(--color-brand-50);
  color: var(--color-success);
  font-size: 0.8125rem;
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
.actions-cell .danger {
  color: var(--color-danger);
}
.actions-cell .danger:hover {
  background: rgba(255, 76, 81, 0.12);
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
/* Focusable validation summary at the top of the form. */
.form-errors {
  margin: 1.25rem 1.25rem 0;
  padding: 0.75rem 1rem;
  border-radius: 0.5rem;
  background: rgba(255, 76, 81, 0.12);
  border: 1px solid rgba(255, 76, 81, 0.3);
}
.form-errors:focus {
  outline: 2px solid var(--color-danger);
  outline-offset: 2px;
}
.fe-title {
  margin: 0 0 0.4rem;
  font-weight: 600;
  color: var(--color-danger);
  font-size: 0.875rem;
}
.form-errors ul {
  margin: 0;
  padding-left: 1.1rem;
}
.form-errors a {
  color: var(--color-danger);
  font-size: 0.8125rem;
}
.field-error {
  margin: 0.1rem 0 0;
  color: var(--color-danger);
  font-size: 0.75rem;
}
.req {
  color: var(--color-danger);
}
.fields label.inline {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}
.fields label.inline span {
  order: 2;
}
.conditions {
  display: grid;
  gap: 0.5rem;
}
.condition-row {
  display: flex;
  gap: 0.5rem;
  align-items: center;
}
.condition-row input {
  flex: 1;
  min-width: 0;
}
.conditions .add-cond {
  justify-self: start;
}
.conditions .small {
  padding: 0.3rem 0.7rem !important;
  font-size: 0.75rem !important;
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
