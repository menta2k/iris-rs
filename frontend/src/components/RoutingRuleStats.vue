<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { fetchRuleStats, finished, formatRate, type RuleReport } from '../services/analytics'
import { ruleName } from '../services/messages'
import { useAuthStore } from '../stores/auth'

// Mail per routing rule (spec 029), for the time chosen on the dashboard.
const props = defineProps<{ hours: number }>()

const auth = useAuthStore()
const report = ref<RuleReport | null>(null)
const problem = ref('')

async function load(): Promise<void> {
  const hours = props.hours
  problem.value = ''
  try {
    const loaded = await fetchRuleStats(hours)
    // Another time may have been chosen meanwhile.
    if (hours === props.hours) report.value = loaded
  } catch (e: unknown) {
    if (hours === props.hours) problem.value = e instanceof Error ? e.message : 'Unexpected error'
  }
}
onMounted(load)
watch(() => props.hours, load)

/** Mail Logs with the same mail. */
const mailOf = (rule: string) => ({
  path: '/operations/mail-logs',
  query: { ...(rule ? { rule } : { no_rule: 'true' }), hours: String(props.hours) },
})
const rate = (value: number | null): string => (value === null ? '—' : formatRate(value))
</script>

<template>
  <div class="card rules">
    <header>
      <h4>Routing rules</h4>
      <router-link v-if="auth.can('routing:read')" to="/outbound/routing">Edit rules</router-link>
    </header>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <p v-else-if="report && !report.rows.length" class="soft">
      No mail with a known routing rule in this time. Rules are recorded for mail received after the
      configuration was applied with this version.
    </p>
    <div v-else-if="report" class="scroll">
      <table aria-label="Mail per routing rule">
        <thead>
          <tr>
            <th>Rule</th>
            <th class="num">Messages</th>
            <th class="num" title="Of all delivered, bounced and expired messages">Delivered</th>
            <th class="num" title="Refused for good, of the same messages">Bounced</th>
            <th class="num" title="Failed attempts, of all attempts">Deferred</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="row in report.rows" :key="row.rule">
            <td class="name">
              <router-link v-if="auth.can('mail:read')" :to="mailOf(row.rule)">{{ ruleName(row.rule) }}</router-link>
              <template v-else>{{ ruleName(row.rule) }}</template>
            </td>
            <td class="num">{{ finished(row).toLocaleString() }}</td>
            <td class="num">{{ rate(row.delivery_rate) }}</td>
            <td class="num">{{ rate(row.bounce_rate) }}</td>
            <td class="num">{{ report.deferrals_since ? rate(row.deferral_rate) : 'not recorded' }}</td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</template>

<style scoped>
.rules {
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
  margin: 0;
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
.scroll {
  overflow-x: auto;
}
.name {
  min-width: 9rem;
  overflow-wrap: anywhere;
  white-space: normal;
}
.num {
  text-align: right;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}
</style>
