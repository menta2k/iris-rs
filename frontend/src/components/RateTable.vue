<script setup lang="ts">
import { finished, formatRate, type RateRow } from '../services/analytics'

// Rates per provider or source. What is not known is said, not shown as zero.
defineProps<{
  label: string
  rows: RateRow[]
  total?: RateRow
  /** Whether failed attempts are recorded. */
  deferrals: boolean
  selectable?: boolean
  selected?: string | null
}>()
defineEmits<{ select: [key: string] }>()

const keyOf = (row: RateRow): string => row.provider ?? row.source ?? ''
/** What KumoMTA calls its source if no pool is chosen. */
const NO_SOURCE = 'unspecified'
const nameOf = (row: RateRow): string => {
  if (row.name) return row.name
  if (row.source === NO_SOURCE) return 'No VMTA'
  return row.source || 'Not known'
}
</script>

<template>
  <div class="scroll">
    <table>
      <thead>
        <tr>
          <th>{{ label }}</th>
          <th class="num">Messages</th>
          <th class="num" title="Delivered, of all delivered, bounced and expired messages">Delivered</th>
          <th class="num" title="Refused for good, of the same messages">Bounced</th>
          <th class="num" title="Failed attempts, of all attempts">Deferred</th>
          <th class="num" title="Complaints, of all delivered messages">Complaints</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="row in rows" :key="keyOf(row)" :class="{ selected: selectable && selected === keyOf(row) }">
          <td>
            <button
              v-if="selectable && keyOf(row)"
              type="button"
              class="link"
              :aria-pressed="selected === keyOf(row)"
              @click="$emit('select', keyOf(row))"
            >
              {{ nameOf(row) }}
            </button>
            <template v-else>{{ nameOf(row) }}</template>
            <span v-if="row.few" class="few" title="Rates of fewer than 100 messages say little">few messages</span>
          </td>
          <td class="num">{{ finished(row).toLocaleString() }}</td>
          <td class="num">
            <template v-if="row.delivery_rate !== null">
              <span class="meter" aria-hidden="true"><span :style="{ width: row.delivery_rate * 100 + '%' }"></span></span>
              {{ formatRate(row.delivery_rate) }}
            </template>
            <span v-else class="unknown">—</span>
          </td>
          <td class="num">
            <template v-if="row.bounce_rate !== null">{{ formatRate(row.bounce_rate) }}</template>
            <span v-else class="unknown">—</span>
          </td>
          <td class="num">
            <template v-if="row.deferral_rate !== null">{{ formatRate(row.deferral_rate) }}</template>
            <span v-else class="unknown">{{ deferrals ? '—' : 'not recorded' }}</span>
          </td>
          <td class="num">
            <template v-if="row.complaint_rate !== null">{{ formatRate(row.complaint_rate, 2) }}</template>
            <span v-else class="unknown" title="No complaint report has ever arrived from here">no reports</span>
          </td>
        </tr>
      </tbody>
      <tfoot v-if="total && rows.length > 1">
        <tr>
          <th>All</th>
          <td class="num">{{ finished(total).toLocaleString() }}</td>
          <td class="num">{{ total.delivery_rate === null ? '—' : formatRate(total.delivery_rate) }}</td>
          <td class="num">{{ total.bounce_rate === null ? '—' : formatRate(total.bounce_rate) }}</td>
          <td class="num">{{ total.deferral_rate === null ? '—' : formatRate(total.deferral_rate) }}</td>
          <td class="num">{{ total.complaint_rate === null ? '—' : formatRate(total.complaint_rate, 2) }}</td>
        </tr>
      </tfoot>
    </table>
  </div>
</template>

<style scoped>
.scroll {
  overflow-x: auto;
}
.num {
  text-align: right;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}
.selected {
  background: var(--color-brand-50);
}
.link {
  padding: 0;
  border: 0;
  background: none !important;
  color: var(--color-brand-300);
  font-weight: 500;
  text-align: left;
  text-decoration: underline;
  white-space: nowrap;
}
.few,
.unknown {
  color: var(--color-ink-faint);
  font-size: 0.75rem;
}
.few {
  margin-left: 0.5rem;
  white-space: nowrap;
}
.meter {
  display: inline-block;
  width: 4rem;
  height: 0.4rem;
  margin-right: 0.5rem;
  overflow: hidden;
  border-radius: 999px;
  background: var(--color-canvas);
}
.meter > span {
  display: block;
  height: 100%;
  background: var(--color-success);
}
tfoot th,
tfoot td {
  padding: 0.75rem 0.85rem;
  border-top: 1px solid var(--color-line);
  font-weight: 600;
}
tfoot th {
  text-align: left;
}
@media (max-width: 40rem) {
  .meter {
    display: none;
  }
}
</style>
