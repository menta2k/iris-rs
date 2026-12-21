<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { listWorkerErrors, type WorkerError } from '../../services/observe'
import { ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'

const rows = ref<WorkerError[]>([])
const error = ref('')

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function refresh(): Promise<void> {
  error.value = ''
  try {
    rows.value = (await listWorkerErrors()).data
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

onMounted(refresh)
</script>

<template>
  <section>
    <PageHeader
      title="Worker Errors"
      description="Failures raised by the background stream workers. An empty list means all workers are healthy."
    />
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <div class="card table-card">
      <table>
        <thead>
          <tr>
            <th>Time</th>
            <th>Worker</th>
            <th>Error</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="r in rows" :key="r.id">
            <td class="mono">{{ r.occurred_at }}</td>
            <td>{{ r.worker }}</td>
            <td>{{ r.error }}</td>
          </tr>
          <tr v-if="rows.length === 0">
            <td colspan="3" class="empty">✓ No worker errors — all healthy.</td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>

<style scoped>
.table-card {
  padding: 0;
  overflow: hidden;
}
.table-card :deep(th),
.table-card :deep(td) {
  padding-left: 1.25rem;
}
.mono {
  font-family: var(--font-mono);
  font-size: 0.75rem;
  color: var(--color-ink-soft);
  white-space: nowrap;
}
.empty {
  color: var(--color-success);
  text-align: center;
}
</style>
