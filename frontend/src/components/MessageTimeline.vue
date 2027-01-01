<script setup lang="ts">
import { moveNote } from '../services/queueMoves'
import { computed, ref, watch } from 'vue'
import { investigationPath } from '../services/investigation'
import MessageEvidenceList from './MessageEvidenceList.vue'
import {
  entryTitle,
  getTimeline,
  ruleName,
  statusBadge,
  statusName,
  type MessageTimeline,
} from '../services/messages'

const props = defineProps<{ messageId: string }>()

const timeline = ref<MessageTimeline | null>(null)
const problem = ref('')
const entries = computed(() => timeline.value?.events.map(event => ({
  ...event, title: entryTitle(event), detail: moveNote(event.response)?.replace(/^Moved /, '') ?? [event.egress_source, event.peer].filter(Boolean).join(' → '),
})) ?? [])
let request = 0

async function load(id: string): Promise<void> {
  const turn = ++request
  timeline.value = null
  problem.value = ''
  try {
    const loaded = await getTimeline(id)
    // Another message may have been selected meanwhile.
    if (turn === request) timeline.value = loaded
  } catch (e: unknown) {
    if (turn === request) problem.value = e instanceof Error ? e.message : 'Unexpected error'
  }
}

watch(() => props.messageId, load, { immediate: true })
</script>

<template>
  <div class="timeline">
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <p v-else-if="!timeline" class="soft">Loading…</p>
    <template v-else>
      <p>
        <span :class="['badge', statusBadge(timeline.message.status)]">
          {{ statusName(timeline.message.status) }}
        </span>
        <RouterLink class="investigate" :to="investigationPath(props.messageId)">
          Open the investigation
        </RouterLink>
      </p>
      <dl>
        <dt>From</dt>
        <dd>{{ timeline.message.sender || '(empty, a bounce message)' }}</dd>
        <dt>To</dt>
        <dd>{{ timeline.message.recipient ?? '—' }}</dd>
        <dt>Routing rule</dt>
        <dd>{{ ruleName(timeline.message.routing_rule) }}</dd>
      </dl>
      <MessageEvidenceList :entries="entries" />
      <p v-if="!timeline.details_recorded" class="soft">
        Receptions and failed attempts are not recorded. An administrator can turn that on in
        <router-link to="/operations/console">Operations Console</router-link> under Global
        Settings.
      </p>
    </template>
  </div>
</template>

<style scoped>
.investigate {
  margin-left: 0.75rem;
  font-size: 0.875rem;
}
.soft {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
dl {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  gap: 0.25rem 0.75rem;
  margin: 0.75rem 0;
}
dt {
  color: var(--color-ink-soft);
}
dd {
  margin: 0;
  overflow-wrap: anywhere;
}
</style>
