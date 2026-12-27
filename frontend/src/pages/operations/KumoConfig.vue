<script setup lang="ts">
import { onMounted, ref } from 'vue'
import {
  applyConfig,
  configStatus,
  previewConfig,
  serviceControl,
  type ApplyReply,
  type KumoPreview,
  type KumoStatus,
  type ServiceControlResult,
} from '../../services/outbound'
import { useAuthStore } from '../../stores/auth'
import { ApiError } from '../../services/http'

const auth = useAuthStore()
const preview = ref<KumoPreview | null>(null)
const status = ref<KumoStatus | null>(null)
const lastApply = ref<ApplyReply | null>(null)
const error = ref('')
const busy = ref(false)
const svcBusy = ref<'' | 'reload' | 'restart'>('')
const svcNote = ref('')

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function refresh(): Promise<void> {
  error.value = ''
  try {
    preview.value = await previewConfig()
    status.value = (await configStatus()).data
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

async function apply(): Promise<void> {
  error.value = ''
  busy.value = true
  try {
    lastApply.value = await applyConfig()
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
  } finally {
    busy.value = false
  }
}

function controlNote(result: ServiceControlResult): string {
  const what = result.action === 'reload' ? 'Reloaded' : 'Restarted'
  const how = result.simulated ? `Simulated: nothing was really ${what.toLowerCase()} on` : `${what} on`
  return `${how} ${result.node_id}. ${result.summary}`
}

async function controlService(action: 'reload' | 'restart'): Promise<void> {
  error.value = ''
  svcNote.value = ''
  svcBusy.value = action
  try {
    const reply = await serviceControl(action)
    svcNote.value = controlNote(reply.data)
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
  } finally {
    svcBusy.value = ''
  }
}

onMounted(refresh)
</script>

<template>
  <section>
    <h2>KumoMTA Config</h2>
    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <div v-if="status?.drift" class="banner banner-warn">
      <span>⚠️</span>
      <span>
        Pending changes not yet applied.
        <template v-if="status.restart_required">A <strong>restart</strong> will be required.</template>
        <template v-else>These will be applied by a hot <strong>reload</strong>.</template>
      </span>
    </div>
    <div v-else-if="status" class="banner banner-ok"><span>✓</span><span>Applied config is up to date.</span></div>

    <div v-if="auth.can('service:control')" class="card svc">
      <div class="svc-head">
        <h3>Service control</h3>
        <p class="hint">
          Reload applies the live config without dropping connections. Restart fully bounces the KumoMTA
          process (drops in-flight SMTP sessions).
        </p>
      </div>
      <div class="svc-row">
        <button type="button" :disabled="svcBusy !== ''" @click="controlService('reload')">
          {{ svcBusy === 'reload' ? 'Reloading…' : 'Reload' }}
        </button>
        <button type="button" class="danger" :disabled="svcBusy !== ''" @click="controlService('restart')">
          {{ svcBusy === 'restart' ? 'Restarting…' : 'Restart' }}
        </button>
        <span v-if="svcNote" class="ok" role="status">{{ svcNote }}</span>
      </div>
    </div>

    <div v-if="preview" class="card preview">
      <div class="meta">
        <span>Checksum <code>{{ preview.checksum.slice(0, 12) }}</code></span>
        <span :class="['badge', preview.valid ? 'badge-ok' : 'badge-off']">
          {{ preview.valid ? 'lint ok' : 'invalid' }}
        </span>
      </div>
      <ul v-if="preview.lint_issues.length" class="lint">
        <li v-for="(issue, i) in preview.lint_issues" :key="i">{{ issue }}</li>
      </ul>

      <div class="apply-row">
        <button
          v-if="auth.can('vmta:write')"
          type="button"
          :disabled="busy || !preview.valid"
          @click="apply"
        >
          {{ busy ? 'Applying…' : 'Apply configuration' }}
        </button>
        <span v-if="lastApply" class="ok">
          Applied ({{ lastApply.restarted ? 'restarted' : 'reloaded' }}).
          <template v-if="lastApply.manual_restart_required">Manual restart required.</template>
        </span>
      </div>

      <h3>Generated policy</h3>
      <pre class="policy">{{ preview.content }}</pre>
    </div>
  </section>
</template>

<style scoped>
.preview {
  display: grid;
  gap: 1rem;
}
.meta {
  display: flex;
  align-items: center;
  gap: 0.75rem;
  font-size: 0.875rem;
  color: var(--color-ink-soft);
}
.lint {
  margin: 0;
  padding-left: 1.1rem;
  color: var(--color-danger);
  font-size: 0.875rem;
}
.apply-row {
  display: flex;
  align-items: center;
  gap: 1rem;
}
.svc {
  display: grid;
  gap: 0.75rem;
}
.svc-head .hint {
  margin: 0.25rem 0 0;
  font-size: 0.875rem;
  color: var(--color-ink-soft);
}
.svc-row {
  display: flex;
  align-items: center;
  gap: 0.75rem;
}
.svc-row .danger {
  border-color: var(--color-danger);
  color: var(--color-danger);
}
.policy {
  max-height: 26rem;
  margin: 0;
}
</style>
