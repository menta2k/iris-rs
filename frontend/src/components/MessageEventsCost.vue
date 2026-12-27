<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { formatBytes, getStorageEstimate, type StorageEstimate } from '../services/messages'

const estimate = ref<StorageEstimate | null>(null)
const unknown = ref(false)

const perDay = computed(() => {
  const e = estimate.value
  return e ? `${formatBytes(e.bytes_per_day_min)} to ${formatBytes(e.bytes_per_day_max)}` : ''
})
const inTotal = computed(() => {
  const e = estimate.value
  if (!e?.retention_days) return 'They are never deleted. Change that under Retention.'
  const [min, max] = [e.bytes_per_day_min, e.bytes_per_day_max].map((b) =>
    formatBytes(b * e.retention_days!),
  )
  return `They are deleted after ${e.retention_days} days, so up to ${min} to ${max} in total before compression.`
})

onMounted(async () => {
  try {
    estimate.value = await getStorageEstimate()
  } catch {
    unknown.value = true
  }
})
</script>

<template>
  <span v-if="unknown">The space needed is not known at the moment.</span>
  <span v-else-if="estimate?.messages_per_day">
    With {{ estimate.messages_per_day.toLocaleString() }} messages a day, as in the last week, this
    needs about {{ perDay }} a day. {{ inTotal }}
  </span>
  <span v-else-if="estimate">
    There was no mail in the last week, so the space needed cannot be estimated. An event takes
    about {{ formatBytes(estimate.bytes_per_event) }}, and a message has 1 to 3.
  </span>
</template>
