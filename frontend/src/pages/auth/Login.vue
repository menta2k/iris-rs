<script setup lang="ts">
import { nextTick, ref } from 'vue'
import { useRouter } from 'vue-router'
import { useAuthStore } from '../../stores/auth'
import { ApiError } from '../../services/http'

type Step = 'credentials' | 'mfa'

const auth = useAuthStore()
const router = useRouter()

const step = ref<Step>('credentials')
const email = ref('')
const reveal = ref(false)
const password = ref('')
const code = ref('')
const mfaToken = ref('')
const error = ref('')
const errorRef = ref<HTMLElement | null>(null)
const busy = ref(false)

function messageOf(e: unknown): string {
  if (e instanceof ApiError) {
    return e.message
  }
  return e instanceof Error ? e.message : 'Unexpected error'
}

/** Surface a failure and move keyboard/SR focus to the alert. */
async function fail(e: unknown): Promise<void> {
  error.value = messageOf(e)
  await nextTick()
  errorRef.value?.focus()
}

async function submitCredentials(): Promise<void> {
  error.value = ''
  busy.value = true
  try {
    const outcome = await auth.login(email.value, password.value)
    if (outcome.kind === 'mfa_required') {
      mfaToken.value = outcome.mfaToken
      step.value = 'mfa'
    } else {
      await router.push('/')
    }
  } catch (e: unknown) {
    await fail(e)
  } finally {
    busy.value = false
  }
}

async function submitMfa(): Promise<void> {
  error.value = ''
  busy.value = true
  try {
    await auth.verifyMfa(mfaToken.value, code.value)
    await router.push('/')
  } catch (e: unknown) {
    await fail(e)
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div class="login-wrap">
    <div class="login card">
      <div class="login-head">
        <span class="login-mark" aria-hidden="true">I</span>
        <h2>Iris</h2>
        <p class="sub">KumoMTA Admin</p>
      </div>

      <form v-if="step === 'credentials'" class="login-form" @submit.prevent="submitCredentials">
        <label>
          Email
          <input v-model="email" type="email" name="email" autocomplete="username" required />
        </label>
        <label>
          Password
          <input
            v-model="password"
            :type="reveal ? 'text' : 'password'"
            name="password"
            autocomplete="current-password"
            required
          />
        </label>
        <button type="button" class="tab reveal" :aria-pressed="reveal" @click="reveal=!reveal">{{reveal?'Hide':'Show'}} password</button>
        <button type="submit" class="full" :disabled="busy">
          {{ busy ? 'Signing in…' : 'Continue' }}
        </button>
      </form>

      <form v-else class="login-form" @submit.prevent="submitMfa">
        <p class="sub">Enter the 6-digit code from your authenticator.</p>
        <label>
          Code
          <input
            v-model="code"
            name="code"
            inputmode="numeric"
            autocomplete="one-time-code"
            required
          />
        </label>
        <button type="submit" class="full" :disabled="busy">Verify</button>
      </form>

      <p v-if="error" ref="errorRef" class="error" role="alert" tabindex="-1">{{ error }}</p>
    </div>
  </div>
</template>

<style scoped>
.reveal {color:var(--color-brand-300);justify-self:end;font-size:.875rem}
.login-wrap {
  width: 100%;
  min-height: calc(100vh - 3.5rem);
  display: flex;
  justify-content: center;
  align-items: flex-start;
  padding-top: 7rem;
}
.login {
  width: 22rem;
  display: grid;
  gap: 1.4rem;
  padding: 2.25rem;
}
.login-head {
  display: grid;
  justify-items: center;
  gap: 0.15rem;
}
.login-mark {
  width: 2.4rem;
  height: 2.4rem;
  display: grid;
  place-items: center;
  border-radius: 0.5rem;
  background: var(--color-brand-600);
  color: #fff;
  font-weight: 700;
  font-size: 1.2rem;
  margin-bottom: 0.5rem;
}
.login-head :deep(h2) {
  margin: 0;
  font-size: 1.6rem;
}
.sub {
  color: var(--color-ink-soft);
  font-size: 0.875rem;
  margin: 0;
}
.login-form {
  display: grid;
  gap: 1rem;
}
.full {
  width: 100%;
}
</style>
