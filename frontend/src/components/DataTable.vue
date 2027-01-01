<script setup lang="ts" generic="T extends object">
import { computed, ref, watch } from 'vue'
import { useViewQuery } from '../composables/useViewQuery'
import { notify } from '../services/feedback'
import { copyText } from '../services/copyText'

const props = defineProps<{
  name: string
  rows: T[]
  columns: readonly string[]
  labels?: Record<string,string>
  value?: (row:T, key:string) => string
  loading?: boolean
  error?: string
  empty?: string
  paged?: boolean
  actions?: boolean
  interactive?: boolean
  describe?: (row:T) => string
  exportable?: boolean
}>()
const emit = defineEmits<{open:[row:T]}>()
const hidden = ref<string[]>([])
const compact = ref(false)
const view = useViewQuery()
const requestedSort = view.get('sort')
const sort = ref(props.columns.includes(requestedSort) ? requestedSort : '')
const desc = ref(view.get('direction') === 'desc')
watch([sort, desc], () => view.save({
  sort: sort.value, direction: sort.value && desc.value ? 'desc' : undefined,
}))
const visible = computed(() => props.columns.filter(c => !hidden.value.includes(c)))
const label = (key:string) => props.labels?.[key] ?? key.replace(/_/g,' ').replace(/^./, c => c.toUpperCase())
const raw = (row:T, c:string) => row[c as keyof T]
const display = (row:T, c:string) => props.value?.(row,c) ?? String(raw(row,c) ?? '—')
const collator = new Intl.Collator(undefined,{numeric:true,sensitivity:'base'})
const ordered = computed(() => {
  const c = sort.value
  if (!c || !visible.value.includes(c)) return props.rows
  return [...props.rows].sort((a,b) => {
    const x = raw(a,c), y = raw(b,c)
    const result = typeof x === 'number' && typeof y === 'number' ? x-y : collator.compare(display(a,c),display(b,c))
    return desc.value ? -result : result
  })
})
function order(c:string) {
  if (sort.value !== c) { sort.value=c; desc.value=false }
  else if (!desc.value) desc.value=true
  else sort.value=''
}
function toggleColumn(key:string) {
  if (sort.value === key) sort.value = ''
  hidden.value = hidden.value.includes(key) ? hidden.value.filter(k => k !== key) : [...hidden.value, key]
}
function csv() {
  const escape = (s:string) => '"' + (/^[\s]*[=+@-]|^[\t\r\n]/.test(s) ? "'" : '') + s.replaceAll('"','""') + '"'
  const lines = [visible.value.map(label), ...ordered.value.map(row => visible.value.map(c => display(row,c)))]
  const blob = new Blob([lines.map(line => line.map(escape).join(',')).join('\r\n')], {type:'text/csv;charset=utf-8'})
  const link = document.createElement('a')
  link.download = props.name + '.csv'
  link.href = URL.createObjectURL(blob)
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href),1000)
  notify('CSV prepared for download')
}
</script>

<template>
  <div class="records" :class="{ compact }">
    <div class="table-tools">
      <span>{{ paged ? 'Sort this page' : 'Sort records' }}</span>
      <select aria-label="Sort column" :value="sort" @change="order(($event.target as HTMLSelectElement).value)">
        <option value="">Default order</option>
        <option v-for="c in visible" :key="c" :value="c">{{ label(c) }}</option>
      </select>
      <button v-if="sort" type="button" class="btn-ghost" @click="desc=!desc">{{ desc ? 'Descending' : 'Ascending' }}</button>
      <details>
        <summary>View</summary>
        <div class="choices card">
          <label><input v-model="compact" type="checkbox" /> Compact rows</label>
          <strong>Visible columns</strong>
          <label v-for="c in columns" :key="c">
            <input type="checkbox" :checked="!hidden.includes(c)" :disabled="visible.length===1 && visible.includes(c)"
              @change="toggleColumn(c)" /> {{ label(c) }}
          </label>
        </div>
      </details>
      <button v-if="exportable" class="btn-ghost" type="button" :disabled="!rows.length || loading" @click="csv">Export {{ paged ? 'page' : 'CSV' }}</button>
    </div>
    <div class="record-frame" :aria-busy="loading">
      <table :aria-label="name">
        <thead><tr>
          <th v-for="c in visible" :key="c" :aria-sort="sort===c ? desc ? 'descending':'ascending':'none'">
            <button type="button" class="tab" @click="order(c)">{{ label(c) }} {{ sort===c ? desc ? '↓':'↑' : '↕' }}</button>
          </th>
          <th v-if="actions">Actions</th>
        </tr></thead>
        <tbody>
          <tr v-for="(row,i) in ordered" :key="String(raw(row,'id') ?? i)" :class="{row:interactive}"
            :tabindex="interactive ? 0 : undefined" :role="interactive ? 'button' : undefined"
            :aria-label="describe?.(row)" @click="interactive && emit('open',row)"
            @keydown.enter.self="interactive && emit('open',row)" @keydown.space.self="interactive && (emit('open',row), $event.preventDefault())">
            <td v-for="c in visible" :key="c" :data-label="label(c)">
              <div class="cell">
                <slot :name="c" :row="row" :text="display(row,c)">{{ display(row,c) }}</slot>
                <button v-if="!interactive && /^(email|id|ip|address|domain|recipient|source_ip|message_id|actor_email)$/.test(c) && raw(row,c)"
                  type="button" class="tab copy" :aria-label="'Copy '+label(c)" title="Copy" @click.stop="copyText(display(row,c))">⧉</button>
              </div>
            </td>
            <td v-if="actions" class="row-actions"><div><slot name="actions" :row="row" /></div></td>
          </tr>
          <tr v-if="!rows.length"><td class="blank" :colspan="visible.length + Number(!!actions)">
            {{ loading ? 'Loading…' : error ? 'Records unavailable' : empty || 'No records.' }}
          </td></tr>
        </tbody>
      </table>
    </div>
  </div>
</template>

<style scoped>
.table-tools,.row-actions>div {display:flex;flex-wrap:wrap;gap:.5rem;align-items:center}
.table-tools {margin:.75rem 0;color:var(--color-ink-soft);font-size:.8125rem}
.table-tools select,.table-tools button,.table-tools summary {width:auto;font-size:.8125rem;padding:.38rem .65rem}
.table-tools details {position:relative;margin-left:auto}
.table-tools summary {cursor:pointer;border:1px solid var(--color-line);border-radius:.5rem}
.choices {position:absolute;right:0;top:calc(100% + .4rem);width:13rem;max-height:50vh;overflow:auto;display:grid;gap:.6rem;z-index:5;box-shadow:0 12px 32px #0005}
.choices label {cursor:pointer}
.record-frame {background:var(--color-surface);border:1px solid var(--color-line);border-radius:.8rem;overflow:auto;max-height:72vh}
th {position:sticky;top:0;z-index:1}
td {vertical-align:middle}
.cell {overflow-wrap:anywhere;min-width:5rem}
.copy {color:var(--color-brand-300);padding:0 .4rem}
.row {cursor:pointer}
.row:focus-visible {outline-offset:-3px}
.compact td {padding-block:.35rem}
.blank {text-align:center;padding:2rem;color:var(--color-ink-soft)}
@media(max-width:760px){
  .record-frame {max-height:none;overflow:visible;background:none;border:0}
  table,tbody,tr,td {display:block;width:100%}
  thead {display:none}
  tr {padding:.8rem 1rem;margin-bottom:.75rem;background:var(--color-surface);border:1px solid var(--color-line);border-radius:.8rem}
  td {border:0;padding:.32rem 0}
  td[data-label] {display:grid;grid-template-columns:30% minmax(0,1fr);gap:.6rem}
  td[data-label]::before {content:attr(data-label);font-size:.8125rem;color:var(--color-ink-soft);overflow-wrap:anywhere}
  .row-actions {margin-top:.5rem;border-top:1px solid var(--color-line);padding-top:.75rem}
  .table-tools>span {display:none}
  .table-tools select {max-width:45%}
  .cell {min-width:0}
  .choices {position:fixed;top:25%;right:1rem}
}
</style>
