<script setup lang="ts">
import { computed } from 'vue'
import ConfigDiff from './ConfigDiff.vue'
import { entityName, type RestorePlan } from '../services/configHistory'

const props = defineProps<{ plan: RestorePlan; busy: boolean }>()
defineEmits<{ (e: 'restore'): void; (e: 'cancel'): void }>()

const nothing = computed(
  () => !props.plan.changes.length && !props.plan.disabled.length && !props.plan.removed.length,
)
</script>

<template>
  <section class="card restore" aria-label="Restore">
    <h3>Restore v{{ plan.from_version }}</h3>
    <div v-if="plan.obstacles.length">
      <p class="error">This version cannot be restored:</p>
      <ul>
        <li v-for="o in plan.obstacles" :key="o.message">{{ o.message }}</li>
      </ul>
    </div>
    <template v-else>
      <p v-if="nothing">The saved configuration is the same as in this version already.</p>
      <p v-else>This changes the saved configuration. Mail is not affected until you apply it.</p>
      <ConfigDiff v-if="plan.changes.length" :changes="plan.changes" />
      <div v-if="plan.disabled.length">
        <p>Added since then, will be <strong>disabled</strong>:</p>
        <ul>
          <li v-for="e in plan.disabled" :key="e.entity + e.name">
            {{ entityName(e.entity) }} {{ e.name }}
          </li>
        </ul>
      </div>
      <div v-if="plan.removed.length">
        <p>Added since then, will be <strong>deleted</strong>, because it cannot be disabled:</p>
        <ul>
          <li v-for="e in plan.removed" :key="e.entity + e.name">
            {{ entityName(e.entity) }} {{ e.name }}
          </li>
        </ul>
      </div>
      <details v-if="plan.not_restorable.length">
        <summary>Differs, but is not restored ({{ plan.not_restorable.length }})</summary>
        <p class="soft">
          Change SMTP users on their own page, and the other settings in the configuration file.
        </p>
        <ConfigDiff :changes="plan.not_restorable" />
      </details>
    </template>
    <div class="row">
      <button
        v-if="!plan.obstacles.length && !nothing"
        type="button"
        :disabled="busy"
        @click="$emit('restore')"
      >
        {{ busy ? 'Restoring…' : 'Restore' }}
      </button>
      <button type="button" class="btn-ghost" :disabled="busy" @click="$emit('cancel')">
        {{ plan.obstacles.length || nothing ? 'Close' : 'Cancel' }}
      </button>
    </div>
  </section>
</template>

<style scoped>
.restore {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 1rem;
  font-size: 0.875rem;
}
.restore h3,
.restore p,
.restore ul {
  margin: 0;
}
.restore ul {
  margin-top: 0.4rem;
  padding-left: 1.1rem;
}
.restore summary {
  cursor: pointer;
}
.soft {
  margin: 0.4rem 0 !important;
  color: var(--color-ink-soft);
}
.row {
  display: flex;
  gap: 0.75rem;
}
</style>
