<script setup lang="ts">
import { computed } from 'vue'

const props = withDefaults(
  defineProps<{
    page: number
    pageSize: number
    total: number
    pageSizeOptions?: number[]
  }>(),
  { pageSizeOptions: () => [25, 50, 100] },
)

const emit = defineEmits<{
  (e: 'update:page', value: number): void
  (e: 'update:pageSize', value: number): void
}>()

const totalPages = computed(() => Math.max(1, Math.ceil(props.total / props.pageSize)))
const rangeStart = computed(() => (props.total === 0 ? 0 : (props.page - 1) * props.pageSize + 1))
const rangeEnd = computed(() => Math.min(props.page * props.pageSize, props.total))

/** A compact window of page numbers around the current page. */
const pageNumbers = computed<number[]>(() => {
  const tp = totalPages.value
  const cur = props.page
  const span = 2
  const from = Math.max(1, cur - span)
  const to = Math.min(tp, cur + span)
  const out: number[] = []
  for (let p = from; p <= to; p++) out.push(p)
  return out
})

function go(p: number): void {
  const clamped = Math.min(Math.max(1, p), totalPages.value)
  if (clamped !== props.page) emit('update:page', clamped)
}

function onSize(e: Event): void {
  emit('update:pageSize', Number((e.target as HTMLSelectElement).value))
}
</script>

<template>
  <div class="pager">
    <span class="range">
      {{ rangeStart }}–{{ rangeEnd }} of {{ total.toLocaleString() }}
    </span>

    <div class="controls">
      <label class="size">
        Rows
        <select :value="pageSize" @change="onSize">
          <option v-for="o in pageSizeOptions" :key="o" :value="o">{{ o }}</option>
        </select>
      </label>

      <nav class="pages" aria-label="Pagination">
        <button type="button" class="btn-ghost" :disabled="page <= 1" @click="go(1)" aria-label="First page">«</button>
        <button type="button" class="btn-ghost" :disabled="page <= 1" @click="go(page - 1)" aria-label="Previous page">‹</button>
        <button
          v-for="p in pageNumbers"
          :key="p"
          type="button"
          :class="['num', p === page ? 'active' : 'btn-ghost']"
          :aria-current="p === page ? 'page' : undefined"
          @click="go(p)"
        >
          {{ p }}
        </button>
        <button type="button" class="btn-ghost" :disabled="page >= totalPages" @click="go(page + 1)" aria-label="Next page">›</button>
        <button type="button" class="btn-ghost" :disabled="page >= totalPages" @click="go(totalPages)" aria-label="Last page">»</button>
      </nav>
    </div>
  </div>
</template>

<style scoped>
.pager {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
  flex-wrap: wrap;
  margin-top: 0.9rem;
  font-size: 0.8125rem;
  color: var(--color-ink-soft);
}
.controls {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 1rem;
}
.size {
  display: flex;
  align-items: center;
  gap: 0.4rem;
}
.size select {
  width: auto;
  padding: 0.25rem 1.5rem 0.25rem 0.5rem;
}
.pages {
  display: flex;
  align-items: center;
  gap: 0.25rem;
}
.pages button {
  min-width: 2rem;
  padding: 0.3rem 0.5rem !important;
  font-size: 0.8125rem !important;
}
.pages button:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}
.pages .num.active {
  background: var(--color-brand-300);
  color: #fff;
  border-radius: 0.4rem;
  font-weight: 600;
}
</style>
