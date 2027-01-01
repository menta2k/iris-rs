<script setup lang="ts">
import { computed } from 'vue'
import type { DmarcShare } from '../../services/dmarc'

// Messages per day, split into those that passed DMARC and those that did not.
const props = defineProps<{ days: DmarcShare[] }>()

const most = computed(() => Math.max(1, ...props.days.map((d) => d.messages)))
const height = (n: number): string => (n / most.value) * 100 + '%'
const about = (d: DmarcShare): string =>
  `${d.name}: ${d.messages.toLocaleString()} messages, ${d.pass.toLocaleString()} passed, ` +
  `${(d.messages - d.pass).toLocaleString()} did not`
const ends = computed(() => [...new Set([props.days[0]?.name, props.days[props.days.length - 1]?.name])].filter(Boolean))
</script>

<template>
  <figure>
    <figcaption>
      <span class="key"><i class="pass"></i>Passed DMARC</span>
      <span class="key"><i class="fail"></i>Did not pass</span>
      <span class="soft">up to {{ most.toLocaleString() }} a day</span>
    </figcaption>
    <div class="plot" aria-hidden="true">
      <div v-for="d in days" :key="d.name" class="slot" :title="about(d)">
        <span v-if="d.messages > d.pass" class="bar fail" :style="{ height: height(d.messages - d.pass) }"></span>
        <span v-if="d.pass > 0" class="bar pass" :style="{ height: height(d.pass) }"></span>
      </div>
    </div>
    <div class="axis soft">
      <span v-for="name in ends" :key="name">{{ name }}</span>
    </div>
    <details>
      <summary>As a table</summary>
      <table aria-label="Messages per day">
        <thead>
          <tr><th>Day (UTC)</th><th class="num">Messages</th><th class="num">Passed</th><th class="num">Did not pass</th></tr>
        </thead>
        <tbody>
          <tr v-for="d in days" :key="d.name">
            <td>{{ d.name }}</td>
            <td class="num">{{ d.messages.toLocaleString() }}</td>
            <td class="num">{{ d.pass.toLocaleString() }}</td>
            <td class="num">{{ (d.messages - d.pass).toLocaleString() }}</td>
          </tr>
        </tbody>
      </table>
    </details>
  </figure>
</template>

<style scoped>
figure {
  margin: 0;
}
figcaption {
  display: flex;
  flex-wrap: wrap;
  gap: 0.25rem 1rem;
  margin-bottom: 0.5rem;
  font-size: 0.8125rem;
}
.key i {
  display: inline-block;
  width: 0.7rem;
  height: 0.7rem;
  margin-right: 0.35rem;
  border-radius: 2px;
}
.soft {
  color: var(--color-ink-faint);
  font-size: 0.75rem;
}
.plot {
  display: flex;
  gap: 2px;
  height: 9rem;
  border-bottom: 1px solid var(--color-line);
}
.slot {
  display: flex;
  flex: 1;
  flex-direction: column;
  justify-content: flex-end;
  gap: 2px;
  min-width: 0;
}
.slot:hover {
  background: var(--color-brand-50);
}
.bar {
  width: 100%;
  min-height: 2px;
}
.bar:first-child {
  border-radius: 3px 3px 0 0;
}
.pass {
  background: var(--color-brand-400);
}
.fail {
  background: var(--color-danger);
}
.axis {
  display: flex;
  justify-content: space-between;
  margin-top: 0.3rem;
}
summary {
  margin-top: 0.5rem;
  cursor: pointer;
  font-size: 0.8125rem;
}
.num {
  text-align: right;
  font-variant-numeric: tabular-nums;
}
</style>
