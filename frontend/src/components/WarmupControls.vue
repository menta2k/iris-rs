<script setup lang="ts">
import {
  eventName, runningWarmup, WARMUP_STATUS, warmupName, warmupProgress,
  type Warmup, type WarmupAction, type WarmupEvent,
} from '../services/sendingIps'

defineProps<{
  schedule: Warmup
  writable: boolean
  busy: boolean
  sourceAvailable: boolean
  sourceEnabled: boolean
  embedded: boolean
  sentToday?: number | null
  events?: WarmupEvent[]
}>()
const emit = defineEmits<{
  move: [action: WarmupAction]
  edit: []
  remove: []
  history: []
  closeHistory: []
}>()
</script>

<template>
  <tr>
    <td>
      <RouterLink v-if="schedule.vmta_id && sourceAvailable && !embedded"
        :to="{ name: 'sending-source', params: { id: schedule.vmta_id } }">{{ warmupName(schedule) }}</RouterLink>
      <template v-else>{{ warmupName(schedule) }}</template>
      <span v-if="schedule.vmta_id && !sourceAvailable" class="soft sub">VMTA unavailable</span>
      <span v-else-if="!schedule.vmta_id" class="soft sub">Unassigned</span>
      <span v-else class="soft sub">{{ schedule.ip }}</span>
    </td>
    <td class="state">
      <span :class="['badge', WARMUP_STATUS[schedule.status][1]]">{{ WARMUP_STATUS[schedule.status][0] }}</span>
      <span v-if="schedule.status === 'paused'" class="soft sub">{{ schedule.pause_reason ?? 'By a person' }}</span>
    </td>
    <td>{{ warmupProgress(schedule) }}</td>
    <td class="num">{{ runningWarmup(schedule) ? schedule.daily_limit?.toLocaleString() ?? '—' : '—' }}</td>
    <td class="num">{{ sentToday?.toLocaleString() ?? '—' }}</td>
    <td class="actions">
      <template v-if="writable">
        <button v-if="schedule.status === 'draft' && schedule.plan.length && sourceEnabled"
          type="button" class="btn-ghost" :disabled="busy" @click="emit('move', 'start')">Start</button>
        <button v-if="sourceAvailable && schedule.status === 'active'" type="button" class="btn-ghost"
          :disabled="busy" @click="emit('move', 'pause')">Pause</button>
        <button v-if="sourceAvailable && schedule.paused_by_iris && schedule.auto_resume"
          type="button" class="btn-ghost" :disabled="busy" @click="emit('move', 'pause')">Keep paused</button>
        <button v-if="sourceAvailable && schedule.status === 'paused'" type="button" class="btn-ghost"
          :disabled="busy" @click="emit('move', 'resume')">Resume</button>
        <button v-if="schedule.status !== 'completed'" type="button" class="btn-ghost" :disabled="busy"
          @click="emit('edit')">Edit</button>
      </template>
      <button type="button" class="btn-ghost" :disabled="busy" @click="emit('history')">History</button>
      <button v-if="writable" type="button" class="btn-ghost" :disabled="busy" @click="emit('remove')">Delete</button>
    </td>
  </tr>
  <Teleport to="body">
    <aside v-if="events" v-focus-trap="{ onClose: () => emit('closeHistory') }" class="drawer" role="dialog"
      aria-modal="true" aria-labelledby="warmup-history-title">
      <h3 id="warmup-history-title">History of {{ warmupName(schedule) }}</h3>
      <p v-if="!events.length">No history recorded.</p>
      <ol v-else class="events">
        <li v-for="(event, i) in events" :key="i">
          <strong>{{ eventName(event.kind) }}</strong> on day {{ event.stage + 1 }}
          <span class="soft sub">{{ new Date(event.at).toLocaleString() }}, {{ event.actor ?? 'Iris' }}</span>
          <span v-if="event.detail" class="sub">{{ event.detail }}</span>
        </li>
      </ol>
      <div class="buttons">
        <button type="button" class="btn-ghost" @click="emit('closeHistory')">Close</button>
      </div>
    </aside>
  </Teleport>
</template>

<style scoped>
.num { text-align: right; font-variant-numeric: tabular-nums; }
.state { min-width: 8rem; }
.sub { display: block; }
.soft { color: var(--color-ink-soft); font-size: .85rem; }
.actions { text-align: right; min-width: 9rem; }
.actions button { margin: .15rem; }
.events { display: grid; gap: .75rem; margin: 0 0 1rem; padding: 0; list-style: none; overflow-wrap: anywhere; }
</style>
