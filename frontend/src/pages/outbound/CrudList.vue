<script setup lang="ts">
import { normalizeDomainName } from '../../services/domainInventory'
import { useUnsavedChanges } from '../../composables/useUnsavedChanges'
import SavedFilters from '../../components/SavedFilters.vue'
import DataTable from '../../components/DataTable.vue'
import { fetchSourceDependencies, sourceId } from '../../services/sendingIps'
import { computed, nextTick, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { ask, notify } from '../../services/feedback'
import { useRoute } from 'vue-router'
import {
  createResource,
  listResource,
  runResourceAction,
  updateResource,
  upsertResource,
} from '../../services/outbound'
import { loadOptions } from './optionSources'
import {
  RESOURCES,
  type FieldSpec,
  type OptionsSource,
  type ResourceSpec,
  type SelectOption,
} from './resources'
import { useAuthStore } from '../../stores/auth'
import { causeLabel } from '../../services/suppressionCauses'
import BounceTester from '../../components/BounceTester.vue'
import ReportEvidence from '../../components/ReportEvidence.vue'
import DmarcSummary from '../../components/dmarc/DmarcSummary.vue'
import { reportCell } from '../../services/dmarc'
import ResourceActions from '../../components/ResourceActions.vue'
import { ApiError } from '../../services/http'
import IntegrationBadge from '../../components/IntegrationBadge.vue'
import DefaultRoute from '../../components/DefaultRoute.vue'
import PageHeader from '../../components/PageHeader.vue'
import ConditionsEditor, { type Condition } from './ConditionsEditor.vue'

type Row = Record<string, unknown>

const route = useRoute()
const auth = useAuthStore()
import Pager from '../../components/Pager.vue'
import { usePagedList } from '../../composables/usePagedList'
import { listPage } from '../../services/paging'

const spec = ref<ResourceSpec>(resolveSpec())
const form = reactive<Row>({})
const domainScope = computed(() => {
  const name = route.query?.domain
  const path = resolveSpec().path
  return typeof name === 'string' && ['/dmarc/reports', '/dkim-domains', '/routing-rules'].includes(path) ? name : ''
})
const {rows, query, page, pageSize, total, error, loading, refresh, reset} = usePagedList<Row>(
  async params => spec.value.paged ? listPage<Row>(spec.value.path, params, spec.value.path === '/dmarc/reports' ? domainScope.value : undefined)
    : {data: await listResource<Row>(spec.value.path)},
  () => !!spec.value.paged,
)
let generation = 0
const saving = ref(false)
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

/** Loaded choices of `optionsSource` selects, by source. */
const loadedOptions = ref<Partial<Record<OptionsSource, SelectOption[]>>>({})

async function loadFieldOptions(): Promise<void> {
  const turn = generation
  const sources = new Set(spec.value.fields.flatMap((f) => f.optionsSource ?? []))
  const loaded = await Promise.all([...sources].map(async (s) => [s, await loadOptions(s)]))
  if (turn === generation) loadedOptions.value = Object.fromEntries(loaded)
}

/** Resolve a select field's choices, expanding a dynamic `optionsSource`. */
function optionsFor(f: FieldSpec): SelectOption[] {
  if (f.optionsSource) {
    // Keep a stored value selectable even if the list could not be loaded.
    const current = String(form[f.key] ?? '')
    const loaded = loadedOptions.value[f.optionsSource] ?? []
    const known = !current || loaded.some((o) => o.value === current)
    return [
      { label: f.noneLabel ?? '— none —', value: '' },
      ...loaded,
      ...(known ? [] : [{ label: loaded.length ? `${current} (not found)` : current, value: current }]),
    ]
  }
  return f.options ?? []
}

const groupsOf = (f: FieldSpec): string[] => [...new Set(optionsFor(f).flatMap((o) => o.group ?? []))]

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
  const turn = generation
  actionBusy.value = true
  try {
    const result = await runResourceAction(action.path)
    if (turn !== generation) return
    const count = result.created
    actionNote.value =
      typeof count === 'number' ? `Default blueprints · ${count} created` : `${action.label} complete.`
    await refresh()
  } catch (e: unknown) {
    if (turn === generation) error.value = messageOf(e)
  } finally {
    if (turn === generation) actionBusy.value = false
  }
}
const canEdit = computed(() => Boolean(spec.value.editable) && canWrite.value)
const canDelete = computed(() => Boolean(spec.value.deletable) && canWrite.value)
const canRunRowAction = computed(() => {
  const action = spec.value.rowAction
  return action !== undefined && auth.can(action.permission)
})
const selected = ref<Row | null>(null)
const bounceRows = computed(() => spec.value.path === '/bounces' && auth.can('suppression:read'))
const bounceReply = ref<string | null>(null)
const reports = computed(() => spec.value.path === '/dmarc/reports' && auth.can('mail:read'))
const probes = computed(() => spec.value.path === '/monitoring/probes' && auth.can('monitoring:read'))
watch(rows, () => { selected.value = null })
async function missing() {
  selected.value = null
  const turn = generation
  await refresh()
  if (turn === generation && !error.value) error.value = 'This record is no longer available.'
}
const canAct = computed(() => spec.value.path === '/vmtas' || bounceRows.value || reports.value || probes.value || canEdit.value || canDelete.value || canRunRowAction.value || (spec.value.signing && canWrite.value))
const singular = computed(
  () => spec.value.singular ?? spec.value.title.replace(/s$/, '').toLowerCase(),
)

function openCreate(): void {
  editingId.value = null
  resetForm()
  if (spec.value.signing && domainScope.value) form.domain = normalizeDomainName(domainScope.value) ?? ''
  initial.value = JSON.stringify(form)
  reveal.value = advanced.value = false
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
    if (f.type === 'password' || f.type === 'secret-text') continue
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
  initial.value = JSON.stringify(form)
  reveal.value = advanced.value = false
  showAdd.value = true
}

const initial = ref('')
useUnsavedChanges(() => showAdd.value && initial.value !== JSON.stringify(form))
const reveal = ref(false)
const advanced = ref(false)
async function closeForm() {
  if (saving.value) return
  if (initial.value !== JSON.stringify(form) && !(await ask('Discard your unsaved changes?', 'Discard'))) return
  showAdd.value = false
}
const ruleScoped = computed(() => spec.value.path === '/routing-rules' && 'rule_id' in route.query)
const sourceScoped = computed(() => spec.value.path === '/vmtas' && 'vmta_id' in route.query)
const filteredRows = computed<Row[]>(() => {
  const exact = spec.value.path === '/routing-rules' ? route.query?.rule :
    spec.value.path === '/vmtas' ? route.query?.vmta : undefined
  let scoped = ruleScoped.value ? rows.value.filter(row => row.id === sourceId(route.query.rule_id)) : sourceScoped.value
    ? rows.value.filter(row => row.id === sourceId(route.query.vmta_id))
    : typeof exact === 'string' && exact ? rows.value.filter(row => row.name === exact) : rows.value
  if (domainScope.value && !spec.value.paged) {
    const domain = normalizeDomainName(domainScope.value)
    scoped = domain ? scoped.filter(row => spec.value.signing ? normalizeDomainName(row.domain) === domain :
      row.match_type === 'sender_domain' && normalizeDomainName(row.match_sender_domain) === domain) : []
  }
  const q = query.value.trim().toLowerCase()
  if (!q || spec.value.paged) return scoped
  return scoped.filter((row) =>
    spec.value.columns.some((c) => display(row[c], c).toLowerCase().includes(q)),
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

async function changed(note?: {ok:boolean; text:string}) {
  const turn = generation
  if (!note) notify('Changes saved')
  actionNote.value = note?.ok ? note.text : ''
  await refresh()
  if (turn === generation && note && !note.ok) error.value = note.text
}

async function failed(e: unknown) {
  const turn = generation
  if (e instanceof ApiError && e.status === 404) await refresh()
  if (turn !== generation) return
  actionNote.value = ''
  error.value = messageOf(e)
}

async function submit(): Promise<void> {
  if (saving.value) return
  const turn = generation
  error.value = ''
  // Client-side validation first: show inline errors + a focusable summary and
  // stop before any request so the user isn't bounced to a bare top error.
  if (!validateAll()) {
    await nextTick()
    summaryRef.value?.focus()
    return
  }
  try {
    saving.value = true
    const body = buildBody()
    if (spec.value.upsert) {
      // Single endpoint handles both create and edit (keyed on a body field).
      await upsertResource(spec.value.path, body)
    } else if (editingId.value) {
      if (spec.value.path === '/vmtas' && body.enabled === false) {
        const id = sourceId(editingId.value)
        const current = (await listResource<Row>('/vmtas')).find(row => row.id === id)
        if (!id || !current || typeof current.name !== 'string') {
          throw new Error('This VMTA is no longer available.')
        }
        if (current.enabled) {
          const dependencies = await fetchSourceDependencies({ vmta_id: id, name: current.name }, auth.can('routing:read'))
          if (turn !== generation) return
          const names = (items: { name: string; enabled: boolean }[]) =>
            items.map(item => item.name + (item.enabled ? '' : ' (disabled)')).join(', ') || 'None found'
          const message = [
            `Disable ${current.name}?`,
            `Groups: ${names(dependencies.groups)}`,
            `Routing rules: ${names(dependencies.rules)}`,
            `Default route: ${dependencies.defaultRoute ?? 'No dependency found'}`,
          ]
          if (dependencies.incomplete) message.push('Dependency information is incomplete. Some routing or group data is unavailable.')
          if (!(await ask(message.join('\n'), 'Disable VMTA')) || turn !== generation) return
        }
      }
      await updateResource(spec.value.path, editingId.value, body)
    } else {
      await createResource(spec.value.path, body)
    }
    if (turn !== generation) return
    editingId.value = null
    resetForm()
    showAdd.value = false
    notify('Saved ' + singular.value)
    await refresh()
  } catch (e: unknown) {
    if (turn === generation) error.value = messageOf(e)
  } finally {
    if (turn === generation) saving.value = false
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
    if ((f.type === 'password' || f.type === 'secret-text') && !String(body[f.key] ?? '').trim()) {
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

function display(value: unknown, column?: string): string {
  const label = column && spec.value.valueLabels?.[column]?.[String(value)]
  if (label) return label
  if (value === null || value === undefined) return '—'
  if (typeof value === 'boolean') return value ? 'yes' : 'no'
  return String(value)
}

watch(showAdd, open => {
  if (!open) resetForm()
})
onUnmounted(() => { generation++ })
onMounted(() => {
  spec.value = resolveSpec()
  resetForm()
  void refresh()
  void loadFieldOptions()
})

// Re-initialize when navigating between resource routes that share this component.
watch(
  [() => route.meta.resource, domainScope, () => sourceScoped.value ? route.query.vmta_id : undefined],
  () => {
    spec.value = resolveSpec()
    resetForm()
    generation++
    reset()
    loadedOptions.value = {}
    actionBusy.value = saving.value = false
    showAdd.value = false
    editingId.value = null
    bounceReply.value = null
    actionNote.value = ''
    void refresh()
    void loadFieldOptions()
  },
)
</script>

<template>
  <section>
    <PageHeader :title="spec.title" :description="spec.description">
      <template #actions>
        <RouterLink v-if="['/routing-rules', '/blueprints', '/automation-rules'].includes(spec.path) && auth.can('routing:read')"
          to="/tools/simulator">Inspect delivery policy</RouterLink>
        <IntegrationBadge v-if="spec.integration" :name="spec.integration" />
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
    <DefaultRoute v-if="spec.path === '/routing-rules'" />

    <Teleport to="body">
      <div v-if="canWrite && showAdd" class="drawer-scrim" @click="closeForm" />
      <aside
        v-if="canWrite && showAdd"
        v-focus-trap="{ onClose: closeForm }"
        class="drawer"
        role="dialog"
        aria-modal="true"
        :aria-label="`${editingId ? 'Edit' : 'New'} ${singular}`"
      >
        <div class="drawer-head">
          <h3>{{ editingId ? 'Edit' : 'New' }} {{ singular }}</h3>
          <button type="button" class="btn-ghost close" aria-label="Close" @click="closeForm">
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
          <p v-if="error" class="error" role="alert">{{ error }}</p>
          <p v-if="visibleFields.some(f=>f.required)" class="muted">* Required fields</p>
          <button v-if="visibleFields.some(f=>f.type==='password')" type="button" class="btn-ghost small" :aria-pressed="reveal" @click="reveal=!reveal">{{ reveal ? 'Hide':'Show' }} passwords</button>
          <button v-if="visibleFields.some(f=>f.type==='json' && !f.required)" type="button" class="btn-ghost" :aria-expanded="advanced" @click="advanced=!advanced">{{ advanced ? 'Hide':'Show' }} advanced JSON settings</button>
          <div class="fields">
            <label v-for="f in visibleFields" v-show="advanced || f.type!=='json' || f.required || !!fieldErrors[f.key]" :key="f.key" :class="{ inline: f.type === 'checkbox' }">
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
                <option v-for="o in optionsFor(f).filter((o) => !o.group)" :key="o.value" :value="o.value">{{ o.label }}</option>
                <optgroup v-for="g in groupsOf(f)" :key="g" :label="g">
                  <option v-for="o in optionsFor(f).filter((o) => o.group === g)" :key="o.value" :value="o.value">{{ o.label }}</option>
                </optgroup>
              </select>
              <textarea
                v-else-if="f.type === 'secret-text'"
                :id="`field-${f.key}`"
                v-model="form[f.key] as string"
                rows="6"
                class="mono"
                autocomplete="off"
                spellcheck="false"
                :placeholder="f.placeholder"
              ></textarea>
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
              <ConditionsEditor
                v-else-if="f.type === 'conditions'"
                :id="`field-${f.key}`"
                :model-value="conditionsOf(f.key)"
                @update:model-value="form[f.key] = $event"
                @blur="onBlurField(f)"
              />
              <input
                v-else-if="f.type !== 'checkbox'"
                :id="`field-${f.key}`"
                v-model="form[f.key]"
                :type="f.type==='password' && reveal ? 'text' : f.type"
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
            <button type="button" class="btn-ghost" @click="closeForm">Cancel</button>
            <button type="submit" :disabled="saving">{{ editingId ? 'Save' : 'Create' }} {{ singular }}</button>
          </div>
        </form>
      </aside>
    </Teleport>

    <p v-if="domainScope">
      {{ spec.path === '/routing-rules' ? 'Rules that explicitly match this From domain' : 'Showing records for' }}
      <strong>{{ domainScope }}</strong> · <RouterLink :to="route.path">Show all</RouterLink>
    </p>
    <DmarcSummary v-if="reports" :domain="domainScope" />
    <aside v-if="bounceReply !== null" v-focus-trap="{ onClose: () => (bounceReply = null) }"
      class="drawer" role="dialog" aria-modal="true" aria-label="Test bounce reply">
      <button type="button" class="btn-ghost" aria-label="Close tester" @click="bounceReply = null">Close</button>
      <BounceTester :response="bounceReply" />
    </aside>
    <ReportEvidence v-if="selected && (reports || probes)" :row="selected" :probe="probes"
      @close="selected = null" @missing="missing" />
    <div class="toolbar">
      <input v-model="query" type="search" class="search" :placeholder="`Search ${spec.title.toLowerCase()}…`" />
      <span v-if="!spec.paged" class="count">{{ filteredRows.length }} of {{ rows.length }}</span>
    </div>

    <p v-if="ruleScoped"><RouterLink to="/outbound/routing">All routing rules</RouterLink></p>
    <p v-if="sourceScoped"><RouterLink to="/outbound/vmtas">All VMTAs</RouterLink></p>
    <SavedFilters :scope="spec.path" :filters="{q:query}" @apply="query=$event.q" />
    <Pager v-if="spec.paged" v-model:page="page" v-model:page-size="pageSize" :total="total" />
    <DataTable :key="spec.path" :name="spec.title" :rows="filteredRows" :columns="spec.columns"
      :value="(row,c)=>(reports && reportCell(row,c)) || display(row[c],c)" :labels="spec.columnLabels" :loading="loading" :error="error" :actions="canAct" :paged="!!spec.paged"
      :exportable="!!spec.paged" :empty="ruleScoped && !query ? 'The selected rule is unavailable.' : sourceScoped && !query ? 'The selected VMTA is unavailable.' : query ? 'No matching records.' : canWrite ? 'Nothing here yet. Use + New above to add the first one.' : 'Nothing here yet.'">
      <template #cause="{row}">{{ causeLabel(typeof row.cause === 'string' ? row.cause : null) || 'Unknown' }}</template>
      <template #actions="{row}">
        <RouterLink v-if="spec.path === '/vmtas' && sourceId(row.id)"
          :to="{ name: 'sending-source', params: { id: sourceId(row.id)! } }"
          :data-return-focus="'vmta-' + row.id">Source details</RouterLink>
        <template v-if="bounceRows">
          <button v-if="typeof row.response === 'string' && row.response.trim()" type="button" class="btn-ghost" @click="bounceReply = row.response">Test reply</button>
          <RouterLink v-if="row.recipient" :to="{ path: '/domain-safety/suppressions', query: { search: String(row.recipient) } }">Suppression history</RouterLink>
        </template>
        <button v-if="reports || probes" type="button" class="btn-ghost small" @click="selected = row">Details</button>
        <ResourceActions :spec="spec" :row="row" :singular="singular"
          @edit="openEdit(row)" @changed="changed" @failed="failed" />
      </template>
    </DataTable>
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
