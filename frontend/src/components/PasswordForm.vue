<script setup lang="ts">
import { ask, notify } from '../services/feedback'
import { ref } from 'vue'

const props = defineProps<{
  personal?: boolean
  credential?: boolean
  target?: string
  save: (password: string, current: string) => Promise<unknown>
}>()
const emit = defineEmits<{ saved: [] }>()
const current = ref('')
const password = ref('')
const revealed = ref(false)
const pending = ref(false)
const error = ref('')
const saved = ref(false)

async function submit() {
  if (pending.value) return
  saved.value = false
  error.value = ''
  if (!password.value.trim()) {
    error.value = 'Enter a new password.'
    return
  }
  if (!props.credential && Array.from(password.value).length < 12) {
    error.value = 'Use at least 12 characters.'
    return
  }
  if (props.target && !(await ask(`Replace the password for ${props.target}?`, 'Replace password'))) return
  pending.value = true
  try {
    await props.save(password.value, current.value)
    notify('Password updated')
    saved.value = true
    emit('saved')
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Password update failed.'
  } finally {
    pending.value = false
    current.value = password.value = ''
  }
}
</script>

<template>
  <form @submit.prevent="submit">
    <label v-if="personal">Current password
      <input v-model="current" :type="revealed?'text':'password'" autocomplete="current-password" required />
    </label>
    <label>New password
      <input v-model="password" :type="revealed?'text':'password'" autocomplete="new-password" required />
    </label>
    <button type="button" class="btn-ghost" :aria-pressed="revealed" @click="revealed=!revealed">{{ revealed?'Hide':'Show' }} password</button>
    <p v-if="error" role="alert" class="error">{{ error }}</p>
    <p v-if="saved" role="status">Password changed.</p>
    <button type="submit" :disabled="pending">Save password</button>
  </form>
</template>

<style scoped>
form, label { display: grid; gap: .6rem; }
button { justify-self: start; }
</style>
