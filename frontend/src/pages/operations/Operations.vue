<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { apiFetch, ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'

interface GlobalSettings {
  bounce_domain: string
  suppression_ttl_secs: number
  auto_suppress_hard_bounces: boolean
  soft_bounce_threshold: number
  fbl_require_verification: boolean
}
interface Monitor {
  enabled: boolean
  notify_email: string
}

const settings = reactive<GlobalSettings>({
  bounce_domain: '',
  suppression_ttl_secs: 2592000,
  auto_suppress_hard_bounces: true,
  soft_bounce_threshold: 5,
  fbl_require_verification: true,
})
const monitor = reactive<Monitor>({ enabled: false, notify_email: '' })
const queueName = ref('default')
const diagnoseSender = ref('')
const rblIp = ref('')
const message = ref('')
const error = ref('')

function msg(e: unknown): string {
  return e instanceof ApiError ? e.message : 'Request failed'
}
async function run(fn: () => Promise<string>): Promise<void> {
  error.value = ''
  message.value = ''
  try {
    message.value = await fn()
  } catch (e: unknown) {
    error.value = msg(e)
  }
}

onMounted(async () => {
  try {
    settings_assign((await apiFetch<{ data: GlobalSettings }>('/global-settings')).data)
    const m = (await apiFetch<{ data: Monitor }>('/system-monitor')).data
    monitor.enabled = m.enabled
    monitor.notify_email = m.notify_email
  } catch (e: unknown) {
    error.value = msg(e)
  }
})
function settings_assign(g: GlobalSettings): void {
  Object.assign(settings, g)
}

function saveSettings(): Promise<void> {
  return run(async () => {
    await apiFetch('/global-settings', { method: 'PUT', body: { ...settings } })
    return 'Global settings saved'
  })
}
function saveMonitor(): Promise<void> {
  return run(async () => {
    await apiFetch('/system-monitor', { method: 'PUT', body: { ...monitor } })
    return 'System monitor saved'
  })
}
function testMonitor(): Promise<void> {
  return run(async () => {
    const r = await apiFetch<{ data: { summary: string } }>('/system-monitor/test', { method: 'POST' })
    return r.data.summary
  })
}
function queueAction(action: string): Promise<void> {
  return run(async () => {
    const r = await apiFetch<{ data: { summary: string } }>('/queues/action', {
      method: 'POST',
      body: { action, queue: queueName.value },
    })
    return r.data.summary
  })
}
function diagnose(): Promise<void> {
  return run(async () => {
    const r = await apiFetch<{ data: unknown }>('/tools/diagnose', { method: 'POST', body: { sender: diagnoseSender.value } })
    return JSON.stringify(r.data)
  })
}
function rblCheck(): Promise<void> {
  return run(async () => {
    const r = await apiFetch<{ data: unknown }>('/tools/rbl-check', { method: 'POST', body: { ip: rblIp.value } })
    return JSON.stringify(r.data)
  })
}
</script>

<template>
  <section>
    <PageHeader
      title="Operations"
      description="Global policy settings, system-monitor alerts, queue control and sender diagnostics."
    />

    <p v-if="message" class="banner banner-ok" role="status"><span>✓</span><span>{{ message }}</span></p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <div class="ops">
      <fieldset>
        <legend>Global Settings</legend>
        <label>Bounce domain <input v-model="settings.bounce_domain" type="text" /></label>
        <label>Suppression TTL (s) <input v-model.number="settings.suppression_ttl_secs" type="number" /></label>
        <label>Soft-bounce threshold <input v-model.number="settings.soft_bounce_threshold" type="number" /></label>
        <label class="check"><input v-model="settings.auto_suppress_hard_bounces" type="checkbox" /> Auto-suppress hard bounces</label>
        <label class="check"><input v-model="settings.fbl_require_verification" type="checkbox" /> FBL requires verification</label>
        <div class="row"><button type="button" @click="saveSettings">Save settings</button></div>
      </fieldset>

      <fieldset>
        <legend>System Monitor</legend>
        <label class="check"><input v-model="monitor.enabled" type="checkbox" /> Enabled</label>
        <label>Notify email <input v-model="monitor.notify_email" type="email" /></label>
        <div class="row">
          <button type="button" @click="saveMonitor">Save</button>
          <button type="button" class="btn-ghost" @click="testMonitor">Send test</button>
        </div>
      </fieldset>

      <fieldset>
        <legend>Queues &amp; Service</legend>
        <label>Queue <input v-model="queueName" type="text" /></label>
        <div class="row">
          <button type="button" @click="queueAction('suspend')">Suspend</button>
          <button type="button" class="btn-ghost" @click="queueAction('resume')">Resume</button>
          <button type="button" class="btn-danger" @click="queueAction('bounce')">Bounce</button>
        </div>
      </fieldset>

      <fieldset>
        <legend>Tools</legend>
        <label>Diagnose sender <input v-model="diagnoseSender" type="text" /></label>
        <div class="row"><button type="button" @click="diagnose">Diagnose</button></div>
        <label>RBL check IP <input v-model="rblIp" type="text" /></label>
        <div class="row"><button type="button" @click="rblCheck">Check</button></div>
      </fieldset>
    </div>
  </section>
</template>

<style scoped>
.ops {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(20rem, 1fr));
  gap: 1.25rem;
  align-items: start;
}
.check {
  display: flex !important;
  align-items: center;
  gap: 0.5rem;
}
.row {
  display: flex;
  gap: 0.5rem;
  margin-top: 0.25rem;
}
.banner {
  margin-bottom: 1rem;
}
</style>
