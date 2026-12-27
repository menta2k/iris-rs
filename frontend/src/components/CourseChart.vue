<script setup lang="ts">
import { computed } from 'vue'
import { formatRate, type CoursePoint } from '../services/analytics'

// Two charts with the same time axis: how much was sent, and the share that failed.
const props = defineProps<{ points: CoursePoint[]; hourly: boolean }>()

const most = computed(() => Math.max(1, ...props.points.map((p) => p.messages)))
const worst = computed(() => Math.max(0.01, ...props.points.map((p) => p.failed ?? 0)))
const label = (at: Date): string =>
  props.hourly
    ? at.toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit' })
    : at.toLocaleDateString(undefined, { month: 'short', day: 'numeric', timeZone: 'UTC' })
const share = (p: CoursePoint): string => (p.failed === null ? 'no mail' : `${formatRate(p.failed)} failed`)
const about = (p: CoursePoint): string =>
  `${label(p.at)}: ${p.messages.toLocaleString()} messages, ${share(p)}`
const ends = computed(() => [props.points[0], props.points[props.points.length - 1]].filter(Boolean))
</script>

<template>
  <div>
    <figure>
      <figcaption>Messages <span class="soft">up to {{ most.toLocaleString() }}</span></figcaption>
      <div class="plot" aria-hidden="true">
        <div v-for="p in points" :key="p.at.getTime()" class="slot" :title="about(p)">
          <span class="bar sent" :style="{ height: (p.messages / most) * 100 + '%' }"></span>
        </div>
      </div>
    </figure>
    <figure>
      <figcaption>Bounced or expired <span class="soft">up to {{ formatRate(worst) }}</span></figcaption>
      <div class="plot" aria-hidden="true">
        <div v-for="p in points" :key="p.at.getTime()" class="slot" :title="about(p)">
          <span class="bar failed" :style="{ height: ((p.failed ?? 0) / worst) * 100 + '%' }"></span>
        </div>
      </div>
      <div class="axis soft">
        <span v-for="p in ends" :key="p.at.getTime()">{{ label(p.at) }}</span>
      </div>
    </figure>
    <details>
      <summary>As a table</summary>
      <table>
        <thead>
          <tr><th>{{ hourly ? 'Hour' : 'Day (UTC)' }}</th><th>Messages</th><th>Bounced or expired</th></tr>
        </thead>
        <tbody>
          <tr v-for="p in points" :key="p.at.getTime()">
            <td>{{ label(p.at) }}</td>
            <td>{{ p.messages.toLocaleString() }}</td>
            <td>{{ p.failed === null ? '—' : formatRate(p.failed) }}</td>
          </tr>
        </tbody>
      </table>
    </details>
  </div>
</template>

<style scoped>
figure {
  margin: 0 0 1rem;
}
figcaption {
  margin-bottom: 0.4rem;
  font-size: 0.8125rem;
}
.soft {
  color: var(--color-ink-faint);
  font-size: 0.75rem;
}
.plot {
  display: flex;
  gap: 2px;
  height: 5rem;
  border-bottom: 1px solid var(--color-line);
}
.slot {
  display: flex;
  flex: 1;
  align-items: flex-end;
  min-width: 0;
}
.slot:hover {
  background: var(--color-brand-50);
}
.bar {
  width: 100%;
  border-radius: 3px 3px 0 0;
}
.sent {
  background: var(--color-brand-400);
}
.failed {
  background: var(--color-danger);
}
.axis {
  display: flex;
  justify-content: space-between;
  margin-top: 0.3rem;
}
summary {
  cursor: pointer;
  font-size: 0.8125rem;
}
</style>
