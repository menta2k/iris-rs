<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { copyText } from '../services/copyText'
import { getReturnAddresses, zoneLines, type ReturnAddresses } from '../services/returnAddresses'

const state = ref<ReturnAddresses | null>(null)
const failed = ref(false)
const lines = computed(() => zoneLines(state.value?.domains ?? []))

async function load(): Promise<void> {
  try {
    state.value = await getReturnAddresses()
    failed.value = false
  } catch {
    failed.value = true
  }
}
onMounted(load)
defineExpose({ load })
</script>

<template>
  <p v-if="failed" class="hint" role="alert">The DNS records could not be loaded.</p>
  <div v-else-if="state?.enabled" class="records">
    <p v-if="state.from_file" class="hint">
      Signed return addresses are turned on in the configuration file of this node.
    </p>
    <p v-if="state.problem" class="problem" role="alert">Not used: {{ state.problem }}.</p>
    <p v-if="!state.domains.length && !state.problem" class="hint">
      No mail gets a signed return address yet: no sending domain has an enabled DKIM key.
    </p>
    <p v-else-if="state.domains.length && !lines" class="hint">
      Add a VMTA with a public address to see the DNS records that are needed.
    </p>
    <details v-else-if="lines" open>
      <summary>DNS records for {{ state.domains.length === 1 ? '1 bounce domain' : `${state.domains.length} bounce domains` }}</summary>
      <p class="hint">
        Create these before you apply. The hosts and addresses are those of the VMTAs. Port 25 of
        the hosts must be open. <router-link to="/tools/self-test">Self Test</router-link> checks them.
      </p>
      <pre tabindex="0" aria-label="DNS records">{{ lines }}</pre>
      <button type="button" class="btn-ghost" @click="copyText(lines)">Copy records</button>
    </details>
  </div>
</template>

<style scoped>
.records {
  margin-bottom: 1rem;
}
.hint {
  margin: 0.2rem 0 0.75rem;
  font-size: 0.8rem;
  color: var(--color-ink-soft);
}
.problem {
  font-size: 0.875rem;
  color: var(--color-danger);
}
summary {
  cursor: pointer;
}
pre {
  max-height: 14rem;
  margin: 0 0 0.5rem;
  overflow: auto;
  font-size: 0.75rem;
}
</style>
