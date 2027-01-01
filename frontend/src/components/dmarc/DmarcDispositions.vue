<script setup lang="ts">
import { computed } from 'vue'

// What the receivers did with the mail: one bar, and the numbers beside it.
const props = defineProps<{ counts: { label: string; count: number }[] }>()

const NAMES: Record<string, string> = {
  none: 'Accepted (none)',
  quarantine: 'Quarantined',
  reject: 'Rejected',
}
const total = computed(() => props.counts.reduce((sum, c) => sum + c.count, 0))
const parts = computed(() =>
  props.counts
    .filter((c) => c.count > 0)
    .map((c) => ({
      key: ['none', 'quarantine', 'reject'].includes(c.label) ? c.label : 'other',
      name: NAMES[c.label] ?? c.label,
      count: c.count,
      share: Math.round((c.count / total.value) * 1000) / 10,
    })),
)
</script>

<template>
  <div>
    <div class="bar" aria-hidden="true">
      <span v-for="p in parts" :key="p.name" :class="p.key" :style="{ flexGrow: p.count }" :title="`${p.name}: ${p.count.toLocaleString()}`"></span>
    </div>
    <ul>
      <li v-for="p in parts" :key="p.name">
        <i :class="p.key"></i>
        <span>{{ p.name }}</span>
        <span class="num">{{ p.count.toLocaleString() }}</span>
        <span class="num soft">{{ p.share }}%</span>
      </li>
    </ul>
  </div>
</template>

<style scoped>
.bar {
  display: flex;
  gap: 2px;
  height: 1rem;
  margin-bottom: 0.75rem;
}
.bar span {
  min-width: 3px;
  border-radius: 3px;
}
ul {
  margin: 0;
  padding: 0;
  list-style: none;
  font-size: 0.875rem;
}
li {
  display: grid;
  grid-template-columns: 0.9rem 1fr auto 3.5rem;
  gap: 0.5rem;
  align-items: center;
  padding: 0.25rem 0;
}
i {
  width: 0.7rem;
  height: 0.7rem;
  border-radius: 2px;
}
.none {
  background: var(--color-success);
}
.quarantine {
  background: var(--color-warn);
}
.reject {
  background: var(--color-danger);
}
.other {
  background: var(--color-idle);
}
.num {
  text-align: right;
  font-variant-numeric: tabular-nums;
}
.soft {
  color: var(--color-ink-faint);
}
</style>
