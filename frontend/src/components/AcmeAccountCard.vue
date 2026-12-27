<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  LETS_ENCRYPT,
  LETS_ENCRYPT_STAGING,
  saveAccount,
  type AcmeAccount,
} from '../services/certificates'

const props = defineProps<{ account: AcmeAccount | null; canWrite: boolean }>()
const emit = defineEmits<{ saved: [] }>()

const OTHER = 'other'
const email = ref('')
const authority = ref(LETS_ENCRYPT_STAGING)
const otherUrl = ref('')
const problem = ref('')
const note = ref('')

watch(
  () => props.account,
  (account) => {
    if (!account) return
    email.value = account.email
    const known = [LETS_ENCRYPT, LETS_ENCRYPT_STAGING].includes(account.directory_url)
    authority.value = known ? account.directory_url : OTHER
    otherUrl.value = known ? '' : account.directory_url
  },
  { immediate: true },
)

const url = computed(() => (authority.value === OTHER ? otherUrl.value : authority.value))

async function save(): Promise<void> {
  problem.value = note.value = ''
  try {
    const switched = props.account !== null && props.account.directory_url !== url.value
    await saveAccount(email.value, url.value)
    note.value = switched
      ? 'Saved. Press Renew on the certificates below to get them from the new authority.'
      : 'Saved.'
    emit('saved')
  } catch (e: unknown) {
    problem.value = e instanceof Error ? e.message : 'Unexpected error'
  }
}
</script>

<template>
  <form class="card setup" aria-label="Certificate authority" @submit.prevent="save">
    <h3>1. Certificate authority</h3>
    <label>
      <span>Email</span>
      <input v-model="email" type="email" required :disabled="!canWrite" />
    </label>
    <label>
      <span>Authority</span>
      <select v-model="authority" :disabled="!canWrite">
        <option :value="LETS_ENCRYPT_STAGING">Let’s Encrypt staging (for a first try)</option>
        <option :value="LETS_ENCRYPT">Let’s Encrypt</option>
        <option :value="OTHER">Other</option>
      </select>
    </label>
    <label v-if="authority === OTHER">
      <span>Directory URL</span>
      <input v-model="otherUrl" type="url" required :disabled="!canWrite" />
    </label>
    <p class="hint">
      <template v-if="authority === LETS_ENCRYPT_STAGING">
        Staging certificates are not trusted by other mail servers.
      </template>
      The first certificate opens the account, which accepts the authority’s terms of service.
    </p>
    <button v-if="canWrite" type="submit">Save</button>
    <p v-if="note" role="status">{{ note }}</p>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
  </form>
</template>
