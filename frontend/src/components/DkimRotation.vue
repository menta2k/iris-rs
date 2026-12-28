<script setup lang="ts">
import { ask } from '../services/feedback'
import { computed, ref } from 'vue'
import { endRotation, startRotation, switchRotation, type DomainHealth } from '../services/domainHealth'
import { ApiError } from '../services/http'

/** Replaces the DKIM key of one domain, step by step. */
const props = defineProps<{ domain: DomainHealth; writable: boolean }>()
const emit = defineEmits<{ changed: [] }>()

const selector = ref('')
const importing = ref(false)
const privateKey = ref('')
const busy = ref(false)
const error = ref('')
const seen = ref<string[]>([])
const rotation = computed(() => props.domain.rotation)
const day = (at: string | null): string => (at ? new Date(at).toLocaleDateString() : '')

async function run(what: () => Promise<unknown>): Promise<void> {
  busy.value = true
  error.value = ''
  seen.value = []
  try {
    await what()
    emit('changed')
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'Request failed'
    const found = e instanceof ApiError ? (e.details as { seen?: string[] }).seen : undefined
    seen.value = found ?? []
  } finally {
    busy.value = false
  }
}
async function start(): Promise<void> {
  const key = importing.value ? privateKey.value.trim() : ''
  await run(() => startRotation(props.domain.id, selector.value.trim(), key))
  if (!error.value) {
    privateKey.value = ''
    importing.value = false
  }
}
async function end(question: string): Promise<void> {
  if ((await ask(question, 'End rotation'))) await run(() => endRotation(props.domain.id))
}
</script>

<template>
  <div class="rotation">
    <h4>DKIM key</h4>
    <p v-if="!rotation || rotation.state === 'retired'">Selector <code>{{ domain.selector }}</code> is in use.</p>
    <p v-if="rotation?.state === 'retired'">
      The old key is deleted. You can now remove the record <code>{{ rotation.old_record_name }}</code> from the DNS.
    </p>
    <form v-if="writable && (!rotation || rotation.state === 'retired')" @submit.prevent="start">
      <label>New selector <input v-model="selector" placeholder="chosen by date" /></label>
      <label class="check"><input v-model="importing" type="checkbox" /> Import a private key</label>
      <label v-if="importing" class="key">
        Private key
        <textarea
          v-model="privateKey"
          rows="6"
          required
          autocomplete="off"
          spellcheck="false"
          placeholder="RSA in PEM form, without a passphrase"
        ></textarea>
      </label>
      <button type="submit" :disabled="busy">{{ importing ? 'Import this key' : 'Make a new key' }}</button>
      <button v-if="rotation" type="button" class="btn-ghost" :disabled="busy" @click="run(() => endRotation(domain.id))">Hide this note</button>
    </form>

    <template v-if="rotation?.state === 'pending' && rotation.record">
      <p>Publish this TXT record. Until you use the new key, mail is signed with <code>{{ domain.selector }}</code>.</p>
      <dl>
        <dt>Name</dt>
        <dd><code>{{ rotation.record.name }}</code></dd>
        <dt>Value</dt>
        <dd><code>{{ rotation.record.value }}</code></dd>
      </dl>
      <div v-if="writable" class="row">
        <button type="button" :disabled="busy" @click="run(() => switchRotation(domain.id))">Check the record and use the new key</button>
        <button type="button" class="btn-ghost" :disabled="busy" @click="end('Discard the new key?')">Discard</button>
      </div>
    </template>

    <template v-if="rotation?.state === 'switched'">
      <p>
        The new key <code>{{ rotation.selector }}</code> is used as soon as you
        <RouterLink to="/operations/kumo-config">apply the configuration</RouterLink>.
      </p>
      <p>
        Keep the record <code>{{ rotation.old_record_name }}</code>: mail signed before is still on its way. Iris deletes
        the old key on {{ day(rotation.removable_at) }}; then you can remove the record.
      </p>
      <button
        v-if="writable"
        type="button"
        class="btn-ghost"
        :disabled="busy"
        @click="end('Delete the old key now? Do this if somebody else may have it. Mail signed with it is still accepted as long as its record is published.')"
      >
        Delete the old key now
      </button>
    </template>

    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="seen.length" class="soft">The DNS has instead: <code>{{ seen.join(' | ') }}</code></p>
  </div>
</template>

<style scoped>
.rotation h4 { margin: 0 0 6px; }
.rotation p { margin: 6px 0; }
.rotation form, .row { display: flex; flex-wrap: wrap; gap: 8px; align-items: end; margin-top: 8px; }
.rotation label { display: grid; gap: 4px; }
.rotation label.check { display: flex; align-items: center; }
.rotation label.key { flex-basis: 100%; }
.key textarea { width: 100%; font-family: var(--font-mono, monospace); }
dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 4px 12px; margin: 8px 0; }
dd { margin: 0; }
code { overflow-wrap: anywhere; }
.soft { color: var(--color-ink-soft); }
.error { color: var(--color-danger); }
</style>
