<script setup lang="ts">
import { ref } from 'vue'
import { ApiError } from '../services/http'
import { checkBlocklists, type BlocklistReply, type BlocklistResult } from '../services/integrations'

const ip = ref('')
const reply = ref<BlocklistReply>()
const error = ref('')
const busy = ref(false)

const RESULTS: Record<BlocklistResult['result'], [string, string]> = {
  listed: ['Listed', 'badge-bad'],
  not_listed: ['Not listed', 'badge-ok'],
  unknown: ['Unknown', 'badge-warn'],
}

async function check(): Promise<void> {
  error.value = ''
  reply.value = undefined
  busy.value = true
  try {
    reply.value = await checkBlocklists(ip.value)
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'Request failed'
  } finally {
    busy.value = false
  }
}

function summary(r: BlocklistReply): string {
  if (r.listed === null) return `Not known whether ${r.ip} is listed: not every list answered.`
  return r.listed ? `${r.ip} is listed.` : `${r.ip} is not listed.`
}
</script>

<template>
  <form class="check" @submit.prevent="check">
    <label>Blocklist check: IP address <input v-model="ip" type="text" required /></label>
    <button type="submit" :disabled="busy">{{ busy ? 'Checking…' : 'Check' }}</button>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <div v-if="reply" role="status">
      <p>{{ summary(reply) }}</p>
      <ul>
        <li v-for="l in reply.lists" :key="l.zone">
          <span :class="['badge', RESULTS[l.result][1]]">{{ RESULTS[l.result][0] }}</span>
          {{ l.zone }} <small v-if="l.detail">{{ l.detail }}</small>
        </li>
      </ul>
    </div>
  </form>
</template>

<style scoped>
.check ul {
  display: grid;
  gap: 0.4rem;
  margin: 0;
  padding: 0;
  list-style: none;
}
.check button {
  margin: 0.25rem 0 0.75rem;
}
</style>
