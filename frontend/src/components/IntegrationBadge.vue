<script setup lang="ts">
import { ref, watch } from 'vue'
import { getIntegration, type Integration, type IntegrationName } from '../services/integrations'
import { useAuthStore } from '../stores/auth'

const props = defineProps<{
  name: IntegrationName
  /** Change it to load the mode again. */
  refreshKey?: number
}>()

const auth = useAuthStore()
const integration = ref<Integration>()

const LABELS: Record<Integration['mode'], [string, string]> = {
  live: ['Live', 'badge-ok'],
  simulated: ['Simulated', 'badge-warn'],
  disabled: ['Off', 'badge-off'],
}

watch(
  () => [props.name, props.refreshKey],
  async () => {
    integration.value = undefined
    if (!auth.can('settings:read')) return
    const name = props.name
    try {
      const found = await getIntegration(name)
      if (name === props.name) integration.value = found
    } catch {
      // The page itself reports that the server cannot be reached.
    }
  },
  { immediate: true },
)
</script>

<template>
  <span v-if="integration" class="integration" :data-mode="integration.mode">
    <span :class="['badge', LABELS[integration.mode][1]]">{{ LABELS[integration.mode][0] }}</span>
    <span v-if="integration.reason" class="reason">{{ integration.reason }}</span>
  </span>
</template>

<style scoped>
.integration {
  display: inline-flex;
  align-items: center;
  gap: 0.5rem;
}
.reason {
  font-size: 0.8rem;
  color: var(--color-ink-soft);
}
</style>
