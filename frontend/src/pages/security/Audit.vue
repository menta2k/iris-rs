<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { listAudit, type AuditEntry } from '../../services/admin'
import { ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'

const entries = ref<AuditEntry[]>([])
const error = ref('')

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

onMounted(async () => {
  try {
    const reply = await listAudit(1, 100)
    entries.value = reply.data
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
})
</script>

<template>
  <section>
    <PageHeader title="Audit Log" description="A record of privileged actions: who did what, to which resource, and whether it succeeded." />
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <div class="card table-card">
      <table>
        <thead>
          <tr>
            <th>When</th>
            <th>Actor</th>
            <th>Action</th>
            <th>Target</th>
            <th>Result</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="e in entries" :key="e.id">
            <td class="mono">{{ e.occurred_at }}</td>
            <td>{{ e.actor_email ?? '—' }}</td>
            <td>{{ e.action }}</td>
            <td>{{ e.target_type ? `${e.target_type}:${e.target_id}` : '—' }}</td>
            <td>
              <span :class="['badge', e.success ? 'badge-ok' : 'badge-off']">{{ e.success ? '✓ ok' : '✗ fail' }}</span>
            </td>
          </tr>
          <tr v-if="entries.length === 0">
            <td colspan="5" class="empty">No audit entries yet.</td>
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
  color: var(--color-ink-faint);
  text-align: center;
}
</style>
