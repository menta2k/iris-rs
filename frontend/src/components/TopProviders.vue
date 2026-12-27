<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { fetchProviders, type RateReport } from '../services/analytics'
import RateTable from './RateTable.vue'

const SHOWN = 5

const report = ref<RateReport | null>(null)
const problem = ref('')

onMounted(async () => {
  try {
    report.value = await fetchProviders({ period: '7d' })
  } catch (e: unknown) {
    problem.value = e instanceof Error ? e.message : 'Unexpected error'
  }
})
</script>

<template>
  <div v-if="problem || report?.rows.length" class="card top">
    <header>
      <h4>Largest providers <span class="soft">last 7 days</span></h4>
      <router-link to="/providers">All providers</router-link>
    </header>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <p v-if="report?.counted_from" class="soft">Older mail is still being counted.</p>
    <RateTable
      v-if="report"
      label="Provider"
      :rows="report.rows.slice(0, SHOWN)"
      :deferrals="report.deferrals_since !== null"
    />
  </div>
</template>

<style scoped>
.top {
  margin-bottom: 1rem;
}
header {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: 0.75rem;
  margin-bottom: 0.75rem;
  font-size: 0.875rem;
}
h4 {
  margin: 0;
  font-size: 0.95rem;
}
.soft {
  color: var(--color-ink-faint);
  font-size: 0.75rem;
  font-weight: 400;
}
</style>
