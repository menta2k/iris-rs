<script setup lang="ts">
import { computed } from 'vue'
import { MOVE_STATES, sourceLabel, type QueueMove } from '../services/queueMoves'

const props = defineProps<{ moves: QueueMove[] }>()
const open = computed(() => props.moves.filter((m) => m.state === 'incomplete' || m.state === 'failed'))
</script>

<template>
  <section v-if="moves.length" class="moves">
    <p v-for="m in open" :key="m.id" class="warning" role="alert">
      Move of {{ sourceLabel(m.source) }} to {{ m.target }} ({{ new Date(m.created_at).toLocaleString() }}):
      {{ m.summary }}.
    </p>
    <details>
      <summary>Moved mail, last 24 hours ({{ moves.length }})</summary>
      <div class="scroll">
        <table class="mobile-records">
          <thead>
            <tr>
              <th scope="col">When</th>
              <th scope="col">From</th>
              <th scope="col">To</th>
              <th scope="col" class="num">Found</th>
              <th scope="col" class="num">Arrived</th>
              <th scope="col">Result</th>
              <th scope="col">By</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="m in moves" :key="m.id">
              <td data-label="When">{{ new Date(m.created_at).toLocaleString() }}</td>
              <td data-label="From">{{ sourceLabel(m.source) }}</td>
              <td data-label="To">{{ m.target }}</td>
              <td data-label="Found" class="num">{{ m.found.toLocaleString() }}</td>
              <td data-label="Arrived" class="num">{{ m.arrived.toLocaleString() }}</td>
              <td data-label="Result">
                <span :class="{ strong: m.state !== 'done' }">{{ MOVE_STATES[m.state] }}</span>
                <span v-if="m.reason" class="soft sub">{{ m.reason }}</span>
              </td>
              <td data-label="By">{{ m.created_by }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </details>
  </section>
</template>

<style scoped>
.moves {
  margin-top: 1.5rem;
}
summary {
  cursor: pointer;
  font-weight: 600;
}
.scroll {
  overflow-x: auto;
}
table {
  width: 100%;
  margin-top: 0.5rem;
}
.num {
  text-align: right;
  font-variant-numeric: tabular-nums;
}
.strong {
  font-weight: 600;
}
.sub {
  display: block;
}
.soft {
  color: var(--color-text-muted, #64748b);
  font-size: 0.85rem;
}
.warning {
  padding: 0.6rem 0.8rem;
  border-left: 3px solid var(--color-warning, #ff9f43);
  background: var(--color-surface-hover, rgba(115, 103, 240, 0.06));
  overflow-wrap: anywhere;
}
</style>
