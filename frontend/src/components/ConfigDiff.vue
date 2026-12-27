<script setup lang="ts">
import { computed } from 'vue'
import { entityName, type Difference } from '../services/configHistory'

const props = defineProps<{
  changes: Difference[]
  policyDiff?: string
  notes?: string[]
}>()

const LABELS = { added: 'Added', removed: 'Removed', changed: 'Changed' }
const BADGES = { added: 'badge-ok', removed: 'badge-off', changed: 'badge-warn' }

function text(value: unknown): string {
  if (value === null || value === undefined || value === '') return 'empty'
  if (typeof value === 'boolean') return value ? 'yes' : 'no'
  if (Array.isArray(value)) return value.length ? value.map(text).join(', ') : 'empty'
  return typeof value === 'object' ? JSON.stringify(value) : String(value)
}

const label = (field: string): string => field.replace(/_/g, ' ')

/** For a new or removed entry, only what is set. */
const rows = computed(() =>
  props.changes.map((c) => ({
    ...c,
    fields: c.fields.map((f) => ({ label: label(f.field), old: text(f.old), new: text(f.new) })),
  })),
)

const lines = computed(() =>
  (props.policyDiff ?? '')
    .split('\n')
    .filter((line, i, all) => line !== '' || i < all.length - 1)
    .map((line, i) => ({
      line,
      kind: i < 2 ? 'file' : { '+': 'add', '-': 'del', '@': 'hunk' }[line[0] ?? ''],
    })),
)
</script>

<template>
  <div class="config-diff">
    <p v-for="note in notes" :key="note" class="note">{{ note }}</p>
    <p v-if="!changes.length && !notes?.length">No differences.</p>
    <ul v-if="rows.length" class="changes">
      <li v-for="(c, i) in rows" :key="i">
        <div class="head">
          <span :class="['badge', BADGES[c.change]]">{{ LABELS[c.change] }}</span>
          <strong>{{ entityName(c.entity) }}</strong>
          <span class="name">{{ c.entity === 'global' ? '' : c.name }}</span>
        </div>
        <dl v-if="c.change === 'changed'">
          <template v-for="f in c.fields" :key="f.label">
            <dt>{{ f.label }}</dt>
            <dd>
              <del>{{ f.old }}</del> <span aria-hidden="true">→</span> <ins>{{ f.new }}</ins>
            </dd>
          </template>
        </dl>
        <details v-else>
          <summary>{{ c.fields.length }} fields</summary>
          <dl>
            <template v-for="f in c.fields" :key="f.label">
              <dt>{{ f.label }}</dt>
              <dd>{{ c.change === 'added' ? f.new : f.old }}</dd>
            </template>
          </dl>
        </details>
      </li>
    </ul>
    <details v-if="policyDiff" class="policy">
      <summary>Generated policy</summary>
      <pre><span v-for="(l, i) in lines" :key="i" :class="l.kind">{{ l.line + '\n' }}</span></pre>
    </details>
  </div>
</template>

<style scoped>
.config-diff {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 0.75rem;
  font-size: 0.875rem;
}
.config-diff p {
  margin: 0;
}
.note {
  color: var(--color-ink-soft);
}
.changes {
  display: grid;
  gap: 0.75rem;
  margin: 0;
  padding: 0;
  list-style: none;
}
.changes li {
  border-left: 2px solid var(--color-line);
  padding-left: 0.75rem;
}
.head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.5rem;
}
.name,
dd {
  overflow-wrap: anywhere;
}
dl {
  display: grid;
  grid-template-columns: minmax(7rem, max-content) 1fr;
  gap: 0.25rem 1rem;
  margin: 0.4rem 0 0;
}
dt {
  color: var(--color-ink-soft);
}
dd {
  margin: 0;
}
del {
  color: var(--color-ink-soft);
}
ins {
  font-weight: 600;
  text-decoration: none;
}
summary {
  cursor: pointer;
}
pre {
  max-height: 26rem;
  margin: 0.5rem 0 0;
}
.add {
  color: var(--color-success);
}
.del {
  color: var(--color-danger);
}
.hunk,
.file {
  color: var(--color-ink-soft);
}
</style>
