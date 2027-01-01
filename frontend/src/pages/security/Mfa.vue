<script setup lang="ts">
import PasswordForm from '../../components/PasswordForm.vue'
import { changePassword } from '../../services/admin'
import { ref } from 'vue'
import { mfaConfirm, mfaDisable, mfaEnroll, type MfaEnrollment } from '../../services/admin'
import { useAuthStore } from '../../stores/auth'
import { ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'

const auth = useAuthStore()
const enrollment = ref<MfaEnrollment | null>(null)
const code = ref('')
const message = ref('')
const error = ref('')

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function startEnroll(): Promise<void> {
  error.value = ''
  message.value = ''
  try {
    enrollment.value = await mfaEnroll()
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

async function confirm(): Promise<void> {
  error.value = ''
  try {
    await mfaConfirm(code.value)
    enrollment.value = null
    code.value = ''
    message.value = 'MFA enabled.'
    await auth.fetchMe()
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

async function disable(): Promise<void> {
  error.value = ''
  try {
    await mfaDisable(code.value)
    code.value = ''
    message.value = 'MFA disabled.'
    await auth.fetchMe()
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}
</script>

<template>
  <section class="mfa">
    <PageHeader title="Password, MFA & Permissions" description="Manage your two-factor authentication and review the permissions granted to your account." />
    <div class="card"><h3>Change password</h3><PasswordForm personal :save="changePassword" /></div>

    <div class="card">
      <h3>Two-factor authentication</h3>
      <p v-if="message" class="ok">{{ message }}</p>
      <p v-if="error" class="error" role="alert">{{ error }}</p>

      <template v-if="enrollment">
        <p class="hint">Scan this URI in your authenticator, then enter a code to confirm:</p>
        <code class="uri">{{ enrollment.otpauth_uri }}</code>
        <form class="inline-form" @submit.prevent="confirm">
          <input v-model="code" placeholder="6-digit code" required />
          <button type="submit">Confirm</button>
        </form>
      </template>

      <template v-else>
        <div class="row">
          <button type="button" @click="startEnroll">Enroll in MFA</button>
        </div>
        <form class="inline-form disable" @submit.prevent="disable">
          <input v-model="code" placeholder="code to disable" />
          <button type="submit" class="btn-danger">Disable MFA</button>
        </form>
      </template>
    </div>

    <div class="card">
      <h3 id="permissions">Your permissions</h3>
      <div class="perms">
        <span v-for="p in auth.user?.permissions ?? []" :key="p" class="badge">{{ p }}</span>
        <span v-if="(auth.user?.permissions ?? []).length === 0" class="hint">No permissions.</span>
      </div>
    </div>
  </section>
</template>

<style scoped>
.mfa {
  display: grid;
  gap: 1.25rem;
  max-width: 44rem;
}
.hint {
  color: var(--color-ink-soft);
  font-size: 0.875rem;
}
.uri {
  display: block;
  word-break: break-all;
  margin: 0.75rem 0;
  padding: 0.6rem 0.75rem;
}
.inline-form {
  display: flex;
  gap: 0.5rem;
  align-items: center;
  max-width: 24rem;
}
.inline-form input {
  flex: 1;
}
.row {
  margin-bottom: 0.75rem;
}
.disable {
  margin-top: 1rem;
}
.perms {
  display: flex;
  flex-wrap: wrap;
  gap: 0.4rem;
}
</style>
