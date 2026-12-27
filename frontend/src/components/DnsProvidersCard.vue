<script setup lang="ts">
import { ask } from '../services/feedback'
import { ref } from 'vue'
import {
  createDnsProvider,
  deleteDnsProvider,
  testDnsProvider,
  type DnsProvider,
} from '../services/certificates'

defineProps<{ providers: DnsProvider[]; canWrite: boolean }>()
const emit = defineEmits<{ changed: [] }>()

const name = ref('cloudflare')
const token = ref('')
const busy = ref(false)
const problem = ref('')
const note = ref('')

async function run(action: () => Promise<string>): Promise<void> {
  problem.value = note.value = ''
  busy.value = true
  try {
    note.value = await action()
  } catch (e: unknown) {
    problem.value = e instanceof Error ? e.message : 'Unexpected error'
  } finally {
    busy.value = false
  }
}

async function check(provider: DnsProvider): Promise<string> {
  const { zones } = await testDnsProvider(provider.id)
  return `The token works for ${zones.join(', ')}.`
}

const add = (): Promise<void> =>
  run(async () => {
    const provider = await createDnsProvider(name.value, token.value)
    token.value = ''
    emit('changed')
    return check(provider)
  })

const remove = (provider: DnsProvider): Promise<void> =>
  run(async () => {
    if (!(await ask(`Delete ${provider.name}? Its token is deleted too.`, 'Delete'))) return ''
    await deleteDnsProvider(provider.id)
    emit('changed')
    return 'Deleted.'
  })
</script>

<template>
  <div class="card setup">
    <h3>2. Cloudflare access</h3>
    <ul v-if="providers.length" class="plain">
      <li v-for="p in providers" :key="p.id">
        <span>{{ p.name }}</span>
        <template v-if="canWrite">
          <button type="button" class="btn-ghost small" :disabled="busy" @click="run(() => check(p))">
            Test
          </button>
          <button type="button" class="btn-ghost small" :disabled="busy" @click="remove(p)">
            Delete
          </button>
        </template>
      </li>
    </ul>
    <form v-if="canWrite" aria-label="Add Cloudflare access" @submit.prevent="add">
      <label>
        <span>Name</span>
        <input v-model="name" type="text" required maxlength="64" />
      </label>
      <label>
        <span>API token</span>
        <input v-model="token" type="password" required autocomplete="off" />
      </label>
      <p class="hint">
        Create a custom token in Cloudflare with Zone:Read and DNS:Edit for the zones of your mail
        hosts. It is stored encrypted and never shown again.
      </p>
      <button type="submit" :disabled="busy">Add and test</button>
    </form>
    <p v-if="note" role="status">{{ note }}</p>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
  </div>
</template>
