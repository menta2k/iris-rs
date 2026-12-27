<script setup lang="ts">
import Pager from '../../components/Pager.vue'
import { usePagedList } from '../../composables/usePagedList'
import { onMounted, ref } from 'vue'
import {
  createUser, resetPassword,
  listRoles,
  listUsers,
  updateUser,
  type Role,
  type User,
} from '../../services/admin'
import { useAuthStore } from '../../stores/auth'
import { ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'

import PasswordForm from '../../components/PasswordForm.vue'
import { useRouter } from 'vue-router'

const router = useRouter()
const auth = useAuthStore()
const {rows:users, query, page, pageSize, total, loading, error, refresh} = usePagedList(listUsers)
const roles = ref<Role[]>([])


/** Only those with full access may give it, or change someone who has it. */
const full = (name: string) => roles.value.find(r => r.name === name)?.permissions.includes('*') ?? name === 'owner'
const mayGive = (name: string) => auth.can('*') || !full(name)
const mayManage = (user: User) => user.roles.every(mayGive)

const newEmail = ref('')
const newPassword = ref('')
const newRole = ref('viewer')

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function loadRoles() {
  try {
    roles.value = await listRoles()
  } catch (e) {
    error.value = messageOf(e)
  }
}

const busy = ref(false)
const target = ref<User | null>(null)
const chosen = ref<string[]>([])
const resetting = ref(false)
const problem = ref('')

function edit(user: User, reset: boolean) {
  target.value = user
  chosen.value = [...user.roles]
  resetting.value = reset
  problem.value = ''
}

async function changeRoles() {
  const user = target.value
  if (busy.value || !user || !window.confirm(`Replace roles for ${user.email}?`)) return
  busy.value = true
  try {
    await updateUser(user.id, {roles: chosen.value})
    target.value = null
    if (user.id === auth.user?.id) {
      auth.logout()
      await router.replace('/login')
    } else await refresh()
  } catch (e) {
    problem.value = messageOf(e)
  } finally {
    busy.value = false
  }
}

async function addUser(): Promise<void> {
  error.value = ''
  if (busy.value) return
  if (Array.from(newPassword.value).length < 12) {
    error.value = 'Use at least 12 characters.'
    return
  }
  busy.value = true
  try {
    await createUser({
      email: newEmail.value,
      password: newPassword.value,
      roles: [newRole.value],
    })
    newEmail.value = ''
    newPassword.value = ''
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
  } finally {
    busy.value = false
  }
}

async function toggleEnabled(user: User): Promise<void> {
  error.value = ''
  if (busy.value || !window.confirm(`${user.enabled ? 'Disable' : 'Enable'} ${user.email}?`)) return
  busy.value = true
  try {
    await updateUser(user.id, { enabled: !user.enabled })
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
  } finally {
    busy.value = false
  }
}

onMounted(refresh)
onMounted(loadRoles)
</script>

<template>
  <section>
    <PageHeader title="Users" description="Operator accounts, their roles, and MFA status. Disable an account to revoke access." />
    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <input v-model="query" type="search" placeholder="Search users…" />
    <Pager v-model:page="page" v-model:page-size="pageSize" :total="total" />
    <div class="card table-card">
      <table>
        <thead>
          <tr>
            <th>Email</th>
            <th>Roles</th>
            <th>Enabled</th>
            <th>MFA</th>
            <th v-if="auth.can('user:write')"></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="u in users" :key="u.id">
            <td>{{ u.email }}</td>
            <td>
              <span v-for="r in u.roles" :key="r" class="badge">{{ r }}</span>
            </td>
            <td>
              <span :class="['badge', u.enabled ? 'badge-ok' : 'badge-off']">{{ u.enabled ? 'yes' : 'no' }}</span>
            </td>
            <td>
              <span :class="['badge', u.mfa_confirmed ? 'badge-ok' : 'badge-off']">{{ u.mfa_confirmed ? 'on' : 'off' }}</span>
            </td>
            <td v-if="auth.can('user:write')" class="actions-cell">
              <template v-if="mayManage(u)">
              <button type="button" class="btn-ghost small" :disabled="busy" @click="edit(u, false)">Edit roles</button>
              <button v-if="u.id !== auth.user?.id" type="button" class="btn-ghost small" :disabled="busy" @click="edit(u, true)">Reset password</button>
              <button type="button" :disabled="busy" class="btn-ghost small"  @click="toggleEnabled(u)">
                {{ u.enabled ? 'Disable' : 'Enable' }}
              </button>
              </template>
            </td>
          </tr>
          <tr v-if="!error && !loading && users.length === 0">
            <td colspan="5" class="empty">No users.</td>
          </tr>
        </tbody>
      </table>
    </div>

    <form v-if="auth.can('user:write')" class="card add" @submit.prevent="addUser">
      <h3>Add user</h3>
      <div class="add-row">
        <input v-model="newEmail" type="email" placeholder="email" required />
        <input v-model="newPassword" type="password" placeholder="password (12+ chars)" required />
        <select v-model="newRole">
          <option v-for="r in roles" :key="r.id" :value="r.name" :disabled="!mayGive(r.name)">{{ r.name }}</option>
        </select>
        <button type="submit" :disabled="busy">Create</button>
      </div>
    </form>
    <Teleport to="body">
      <div v-if="target" class="drawer-scrim" />
      <aside v-if="target" v-focus-trap="{ onClose: () => { if (!busy) target = null } }"
        class="drawer" role="dialog" aria-modal="true" :aria-label="target.email">
        <h3>{{ target.email }}</h3>
        <PasswordForm v-if="resetting" :target="target.email"
          :save="password => resetPassword(target!.id, password)" @saved="target = null" />
        <form v-else @submit.prevent="changeRoles">
          <p v-if="problem" role="alert" class="error">{{ problem }}</p>
          <label v-for="r in roles" :key="r.id" class="role">
            <input v-model="chosen" type="checkbox" :value="r.name" :disabled="!mayGive(r.name)" /> {{ r.name }}
          </label>
          <button type="submit" :disabled="busy">Save roles</button>
        </form>
        <button type="button" class="btn-ghost" :disabled="busy" @click="target = null">Close</button>
      </aside>
    </Teleport>
  </section>
</template>

<style scoped>
.role {display:flex; gap:.6rem; margin:.8rem 0;}
.table-card {
  padding: 0;
  overflow: hidden;
}
.table-card :deep(th),
.table-card :deep(td) {
  padding-left: 1.25rem;
}
.badge + .badge {
  margin-left: 0.3rem;
}
.actions-cell {
  text-align: right;
}
.small {
  padding: 0.3rem 0.65rem !important;
  font-size: 0.75rem !important;
}
.empty {
  color: var(--color-ink-faint);
  text-align: center;
}
.add {
  margin-top: 1.5rem;
}
.add-row {
  display: flex;
  gap: 0.5rem;
  flex-wrap: wrap;
  align-items: center;
}
.add-row input,
.add-row select {
  flex: 1;
  min-width: 11rem;
  width: auto;
}
</style>
