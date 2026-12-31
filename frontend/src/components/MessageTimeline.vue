<script setup lang="ts">
import { ref, watch } from 'vue'
import { investigationPath } from '../services/investigation'
import { causeLabel } from '../services/suppressionCauses'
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

async function load(id: string): Promise<void> {
  timeline.value = null
  problem.value = ''
  try {
    const loaded = await getTimeline(id)
    // Another message may have been selected meanwhile.
    if (id === props.messageId) timeline.value = loaded
  } catch (e: unknown) {
    if (id === props.messageId) problem.value = e instanceof Error ? e.message : 'Unexpected error'
  }
}

/** With seconds and milliseconds, because attempts can follow each other quickly. */
function time(at: string): string {
  return new Date(at).toLocaleString(undefined, {
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
    second: '2-digit',
    fractionalSecondDigits: 3,
  })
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
      <ol aria-label="What happened">
        <li v-for="(e, i) in timeline.events" :key="i" :class="`kind-${e.kind}`">
          <strong>{{ entryTitle(e) }}</strong>
          <time :datetime="e.at">{{ time(e.at) }}</time>
          <p v-if="e.egress_source || e.peer" class="soft">
            <template v-if="e.egress_source">{{ e.egress_source }}</template>
            <template v-if="e.egress_source && e.peer"> → </template>
            <template v-if="e.peer">{{ e.peer }}</template>
          </p>
          <p v-if="e.response" class="answer">{{ e.response }}</p>
          <p v-if="causeLabel(e.cause)" class="cause">Cause: {{ causeLabel(e.cause) }}</p>
        </li>
      </ol>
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
ol {
  margin: 1rem 0;
  padding: 0 0 0 1rem;
  border-left: 2px solid var(--color-line);
  list-style: none;
}
li {
  position: relative;
  padding-bottom: 1rem;
}
li::before {
  content: '';
  position: absolute;
  top: 0.35rem;
  left: calc(-1rem - 6px);
  width: 10px;
  height: 10px;
  border-radius: 50%;
  background: var(--color-info);
}
li.kind-attempt::before {
  background: var(--color-warn);
}
li.kind-bounce_message::before,
li.kind-complaint::before {
  background: var(--color-danger);
}
li p {
  margin: 0.15rem 0 0;
}
time {
  display: block;
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
.answer {
  font-family: var(--font-mono);
  font-size: 0.8125rem;
  overflow-wrap: anywhere;
}
.cause {
  color: var(--color-text-muted, #64748b);
  font-size: 0.8125rem;
}
</style>
