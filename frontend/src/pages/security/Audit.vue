<script setup lang="ts">
import Pager from '../../components/Pager.vue'
import { usePagedList } from '../../composables/usePagedList'
import { onMounted } from 'vue'
import { listAudit } from '../../services/admin'
import PageHeader from '../../components/PageHeader.vue'

const {rows:entries, query, page, pageSize, total, loading, error, refresh} = usePagedList(listAudit)
onMounted(refresh)
</script>

<template>
  <section>
    <PageHeader title="Audit Log" description="A record of privileged actions: who did what, to which resource, and whether it succeeded." />
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <input v-model="query" type="search" placeholder="Search audit log…" />
    <Pager v-model:page="page" v-model:page-size="pageSize" :total="total" />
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
            <td>{{ e.action }}
              <details><summary>Details</summary><pre>{{ JSON.stringify(e.detail, null, 2) }}</pre></details>
            </td>
            <td>{{ e.target_type ? `${e.target_type}:${e.target_id}` : '—' }}</td>
            <td>
              <span :class="['badge', e.success ? 'badge-ok' : 'badge-off']">{{ e.success ? '✓ ok' : '✗ fail' }}</span>
            </td>
          </tr>
          <tr v-if="!error && !loading && entries.length === 0">
            <td colspan="5" class="empty">No audit entries yet.</td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>

<style scoped>
pre {white-space:pre-wrap; overflow-wrap:anywhere; max-width:32rem;}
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
