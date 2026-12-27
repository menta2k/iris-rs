<script setup lang="ts">
import { ref } from 'vue'
import { domainCounts } from '../services/evidence'
import { useLatestRequest } from '../composables/useLatestRequest'

const counts = ref<{domain:string; reports:number}[]>([])
const issue = ref('')
const request = useLatestRequest()
async function load(event: Event) {
  if (!(event.target as HTMLDetailsElement).open) return request.cancel()
  const turn = request.begin()
  issue.value = 'Loading…'
  try {
    const reply = await domainCounts(turn.signal)
    if (!turn.current()) return
    counts.value = reply.data
    issue.value = counts.value.length ? '' : 'No reports.'
  } catch (e) {
    if (turn.current()) issue.value = e instanceof Error ? e.message : 'Counts unavailable.'
  }
}
</script>

<template>
  <details @toggle="load">
    <summary>Report counts across all domains</summary>
    <p v-if="issue">{{ issue }}</p>
    <ul v-else>
      <li v-for="c in counts" :key="c.domain">{{ c.domain }} · {{ c.reports }}</li>
    </ul>
  </details>
</template>
