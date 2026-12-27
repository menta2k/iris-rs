<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { fetchAlertSummary, type AlertSummary } from '../services/alerts'

const EVERY_MS = 30_000

const summary = ref<AlertSummary | null>(null)
const open = computed(() => {
  const s = summary.value
  return s ? s.critical + s.warning + s.info : 0
})
const worst = computed(() => (summary.value?.critical ? 'critical' : summary.value?.warning ? 'warning' : 'info'))
let timer: ReturnType<typeof setInterval> | undefined

async function load(): Promise<void> {
  if (document.hidden) return
  try {
    summary.value = await fetchAlertSummary()
  } catch {
    // The number is not known; the page itself says why.
    summary.value = null
  }
}
onMounted(() => {
  void load()
  timer = setInterval(load, EVERY_MS)
  document.addEventListener('visibilitychange', load)
})
onUnmounted(() => {
  clearInterval(timer)
  document.removeEventListener('visibilitychange', load)
})
</script>

<template>
  <RouterLink v-if="open" to="/operations/alerts" class="alerts" :class="worst">
    {{ open }} {{ open === 1 ? 'open alert' : 'open alerts' }}
  </RouterLink>
</template>

<style scoped>
.alerts {
  padding: 0.25rem 0.7rem;
  border: 1px solid currentcolor;
  border-radius: 999px;
  font-size: 0.8125rem;
  font-weight: 600;
  text-decoration: none;
  white-space: nowrap;
}
.critical { color: var(--color-danger); }
.warning { color: var(--color-warn); }
.info { color: var(--color-info); }
</style>
