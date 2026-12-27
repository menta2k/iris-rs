<script setup lang="ts">
import { ref, watch } from 'vue'
import { probeEvents, rawProbe, type DmarcRecord, type ProbeEvent } from '../services/evidence'
import { useLatestRequest } from '../composables/useLatestRequest'

const props = defineProps<{ row: Record<string,unknown>; probe: boolean }>()
const emit = defineEmits<{ close: []; missing: [] }>()
const request = useLatestRequest()
const events = ref<ProbeEvent[]>([])
const raw = ref<string | null>(null)
const busy = ref(false)
const errors = ref<string[]>([])

watch(() => props.row, async row => {
  const turn = request.begin()
  if (!props.probe) return
  const id = String(row.id)
  events.value = []
  raw.value = null
  errors.value = []
  busy.value = true
  const [message, history] = await Promise.allSettled([rawProbe(id, turn.signal), probeEvents(id, turn.signal)])
  if (!turn.current()) return
  busy.value = false
  for (const result of [message, history]) {
    if (result.status !== 'rejected') continue
    if (result.reason?.status === 404) {
      emit('missing')
      return
    }
    errors.value.push(result.reason?.message ?? 'Could not load evidence.')
  }
  if (message.status === 'fulfilled') raw.value = message.value.data.raw
  if (history.status === 'fulfilled') events.value = history.value.data
}, {immediate:true})
</script>

<template>
  <Teleport to="body">
    <div class="drawer-scrim" @click="emit('close')" />
    <aside v-focus-trap="{onClose: () => emit('close')}" class="drawer" role="dialog" aria-modal="true" aria-label="Report details">
      <button class="btn-ghost" type="button" @click="emit('close')">Close</button>
      <template v-if="probe">
        <h3>{{ row.subject }}</h3>
        <p v-if="busy">Loading…</p>
        <template v-else>
          <p v-if="errors.length" role="alert" class="error">{{ errors.join(' ') }}</p>
          <h4>Events</h4>
          <p v-if="!events.length && !errors.length">No events recorded.</p>
          <article v-for="e in events" :key="e.id">
            {{ e.occurred_at }} · {{ e.event }}
            <pre>{{ JSON.stringify(e.detail,null,2) }}</pre>
          </article>
          <h4>Raw message</h4>
          <pre>{{ raw ?? 'Raw message unavailable.' }}</pre>
        </template>
      </template>
      <template v-else>
        <h3>{{ row.domain }} · {{ row.report_id }}</h3>
        <p v-if="!(row.records as DmarcRecord[])?.length">No records.</p>
        <article v-for="(record,i) in row.records as DmarcRecord[]" :key="i">
          <strong>{{ record.source_ip }} · {{ record.count }} messages</strong>
          <p>{{ record.disposition }} · DKIM {{ record.dkim_result }} · SPF {{ record.spf_result }}</p>
        </article>
      </template>
    </aside>
  </Teleport>
</template>

<style scoped>
pre {white-space:pre-wrap; overflow-wrap:anywhere;}
article {margin:1rem 0;}
</style>
