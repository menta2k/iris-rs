<script setup lang="ts">
import SavedFilters from '../../components/SavedFilters.vue'
import DataTable from '../../components/DataTable.vue'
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
    <SavedFilters scope="security/Audit" :filters="{q:query}" @apply="query=$event.q" />
    <Pager v-model:page="page" v-model:page-size="pageSize" :total="total" />
    <DataTable name="Audit log" :rows="entries" :columns="['occurred_at','actor_email','action','target','success']"
      :labels="{occurred_at:'When', actor_email:'Actor', success:'Result'}" :loading="loading" :error="error" paged
      :value="(e,c) => c==='target' ? e.target_type ? e.target_type + ':' + e.target_id : '—' : String(e[c as keyof typeof e] ?? '—')"
      :empty="query ? 'No matching entries.' : 'No audit entries yet.'">
      <template #action="{row}">{{ row.action }}
        <details><summary>Details</summary><pre>{{ JSON.stringify(row.detail,null,2) }}</pre></details>
      </template>
      <template #success="{row}"><span class="badge" :class="row.success ? 'badge-ok':'badge-bad'">{{ row.success ? 'Success':'Failed' }}</span></template>
    </DataTable>
  </section>
</template>

<style scoped>
pre {white-space:pre-wrap; overflow-wrap:anywhere; max-width:32rem;}
</style>
