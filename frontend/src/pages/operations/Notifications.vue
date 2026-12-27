<script setup lang="ts">
import { ask } from '../../services/feedback'
import { computed, onMounted, reactive, ref } from 'vue'
import ChannelForm from '../../components/ChannelForm.vue'
import IntegrationBadge from '../../components/IntegrationBadge.vue'
import PageHeader from '../../components/PageHeader.vue'
import { deleteChannel, listChannels, testChannel, type Channel } from '../../services/notifications'
import { useAuthStore } from '../../stores/auth'

interface TestResult {
  text: string
  ok: boolean
}

const canWrite = computed(() => useAuthStore().can('settings:write'))
const channels = ref<Channel[]>([])
/** `null` adds a channel; `undefined` closes the form. */
const editing = ref<Channel | null | undefined>()
const results = reactive<Record<string, TestResult>>({})
const testing = ref('')
const problem = ref('')
const changes = ref(0)

const reason = (e: unknown): string => (e instanceof Error ? e.message : 'Unexpected error')

async function load(): Promise<void> {
  problem.value = ''
  try {
    channels.value = await listChannels()
    changes.value += 1
  } catch (e: unknown) {
    problem.value = reason(e)
  }
}

async function saved(): Promise<void> {
  if (editing.value) delete results[editing.value.id]
  editing.value = undefined
  await load()
}

async function test(channel: Channel): Promise<void> {
  testing.value = channel.id
  try {
    const { answer, simulated } = await testChannel(channel.id)
    results[channel.id] = simulated
      ? { ok: false, text: 'Simulated: nothing was sent.' }
      : { ok: true, text: `Accepted: ${answer}` }
  } catch (e: unknown) {
    results[channel.id] = { ok: false, text: reason(e) }
  } finally {
    testing.value = ''
  }
}

async function remove(channel: Channel): Promise<void> {
  if (!(await ask(`Delete ${channel.name}?`, 'Delete'))) return
  try {
    await deleteChannel(channel.id)
    if (editing.value?.id === channel.id) editing.value = undefined
    await load()
  } catch (e: unknown) {
    problem.value = reason(e)
  }
}

onMounted(load)
</script>

<template>
  <section>
    <PageHeader
      title="Notifications"
      description="Where Iris sends messages for operators. For now it only sends the tests you start here."
    >
      <template #actions>
        <IntegrationBadge name="notifications" :refresh-key="changes" />
        <button v-if="canWrite && editing === undefined" type="button" @click="editing = null">
          Add channel
        </button>
      </template>
    </PageHeader>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>

    <ChannelForm
      v-if="editing !== undefined"
      :key="editing?.id ?? 'new'"
      :channel="editing"
      @saved="saved"
      @cancel="editing = undefined"
    />

    <div class="card table-card">
      <table>
        <thead>
          <tr>
            <th>Name</th>
            <th>Sends to</th>
            <th>State</th>
            <th aria-label="Actions"></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="c in channels" :key="c.id">
            <td>{{ c.name }}</td>
            <td class="target">
              {{ c.target }}
              <p v-if="results[c.id]" :class="results[c.id].ok ? 'ok' : 'error'" role="status">
                {{ results[c.id].text }}
              </p>
            </td>
            <td>
              <span :class="['badge', c.enabled ? 'badge-ok' : 'badge-off']">
                {{ c.enabled ? 'enabled' : 'disabled' }}
              </span>
            </td>
            <td class="actions">
              <template v-if="canWrite">
                <button
                  type="button"
                  class="btn-ghost small"
                  :disabled="testing !== ''"
                  @click="test(c)"
                >
                  {{ testing === c.id ? 'Sending…' : 'Send test' }}
                </button>
                <button type="button" class="btn-ghost small" @click="editing = c">Edit</button>
                <button type="button" class="btn-ghost small" @click="remove(c)">Delete</button>
              </template>
            </td>
          </tr>
          <tr v-if="channels.length === 0">
            <td colspan="4" class="empty">No channels yet.</td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>

<style scoped>
.table-card {
  padding: 0;
  overflow-x: auto;
}
.target {
  overflow-wrap: anywhere;
}
.target p {
  margin: 0.35rem 0 0;
}
.actions button + button {
  margin-left: 0.5rem;
}
.actions {
  text-align: right;
  white-space: nowrap;
}
.empty {
  color: var(--color-ink-soft);
  text-align: center;
}
</style>
