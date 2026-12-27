<script setup lang="ts">
import { computed, reactive, ref } from 'vue'
import {
  saveChannel,
  type Channel,
  type EmailConfig,
  type Security,
} from '../services/notifications'

const props = defineProps<{ channel: Channel | null }>()
const emit = defineEmits<{ saved: []; cancel: [] }>()

const PORTS: Record<Security, number> = { starttls: 587, tls: 465, none: 25 }

const form = reactive({
  name: props.channel?.name ?? '',
  kind: props.channel?.kind ?? ('email' as Channel['kind']),
  target: props.channel?.target ?? '',
  enabled: props.channel?.enabled ?? true,
})
const mail = reactive<EmailConfig>({
  smtp_host: '',
  smtp_port: PORTS.starttls,
  security: 'starttls',
  username: '',
  from: '',
  ...props.channel?.config,
})
const secret = ref('')
const problem = ref('')
const busy = ref(false)

const secretHint = computed(() => (props.channel?.has_secret ? 'Leave empty to keep it.' : ''))

async function save(): Promise<void> {
  problem.value = ''
  busy.value = true
  try {
    await saveChannel(
      {
        ...form,
        config: form.kind === 'email' ? { ...mail } : {},
        ...(secret.value ? { secret: secret.value } : {}),
      },
      props.channel?.id,
    )
    emit('saved')
  } catch (e: unknown) {
    problem.value = e instanceof Error ? e.message : 'Unexpected error'
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <form class="card channel" aria-label="Notification channel" @submit.prevent="save">
    <label>
      <span>Name</span>
      <input v-model="form.name" type="text" required maxlength="64" />
    </label>
    <label>
      <span>Send by</span>
      <select v-model="form.kind">
        <option value="email">Email</option>
        <option value="webhook">Webhook</option>
      </select>
    </label>

    <template v-if="form.kind === 'email'">
      <label><span>To</span><input v-model="form.target" type="email" required /></label>
      <label><span>From</span><input v-model="mail.from" type="email" required /></label>
      <label>
        <span>Mail server</span>
        <input v-model="mail.smtp_host" type="text" required placeholder="smtp.example.com" />
      </label>
      <label>
        <span>Encryption</span>
        <select v-model="mail.security" @change="mail.smtp_port = PORTS[mail.security]">
          <option value="starttls">STARTTLS</option>
          <option value="tls">TLS</option>
          <option value="none">None (no sign-in possible)</option>
        </select>
      </label>
      <label>
        <span>Port</span>
        <input v-model.number="mail.smtp_port" type="number" min="1" max="65535" required />
      </label>
      <label v-if="mail.security !== 'none'">
        <span>User name (if needed)</span>
        <input v-model="mail.username" type="text" autocomplete="off" />
      </label>
      <label v-if="mail.security !== 'none' && mail.username">
        <span>Password</span>
        <input v-model="secret" type="password" autocomplete="new-password" />
        <small>{{ secretHint }}</small>
      </label>
      <p class="hint">
        Prefer a mail server other than the one Iris manages, so that a message about a problem with
        it still arrives.
      </p>
    </template>

    <template v-else>
      <label>
        <span>URL</span>
        <input v-model="form.target" type="url" required placeholder="https://" />
      </label>
      <label>
        <span>Signing secret (16 characters or more)</span>
        <input v-model="secret" type="password" autocomplete="new-password" />
        <small>{{ secretHint }}</small>
      </label>
      <p class="hint">
        The receiver can check that a message is from Iris: <code>X-Iris-Signature</code> is
        <code>sha256=</code> and the HMAC-SHA256 of the <code>X-Iris-Timestamp</code> header, a dot
        and the body.
      </p>
    </template>

    <label class="check"><input v-model="form.enabled" type="checkbox" /> Enabled</label>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <div class="row">
      <button type="submit" :disabled="busy">Save</button>
      <button type="button" class="btn-ghost" @click="emit('cancel')">Cancel</button>
    </div>
  </form>
</template>

<style scoped>
.channel {
  display: grid;
  gap: 0.75rem;
  max-width: 32rem;
  margin-bottom: 1.25rem;
}
.channel p {
  margin: 0;
}
.hint {
  font-size: 0.8125rem;
  color: var(--color-ink-soft);
}
.check {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}
.row {
  display: flex;
  gap: 0.5rem;
}
</style>
