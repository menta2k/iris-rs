<script setup lang="ts">
import SavedFilters from '../../components/SavedFilters.vue'
import DataTable from '../../components/DataTable.vue'
import { ask, notify } from '../../services/feedback'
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

import ApiKeyTable from '../../components/ApiKeyTable.vue'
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

const adding = ref(false)
const busy = ref(false)
const target = ref<User | null>(null)
const keysOf = ref<User | null>(null)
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
  if (busy.value || !user || !(await ask(`Replace roles for ${user.email}?`, 'Replace roles'))) return
  busy.value = true
  try {
    await updateUser(user.id, {roles: chosen.value})
    notify('Roles updated')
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
    notify('User created')
    adding.value=false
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
  if (busy.value || !(await ask(`${user.enabled ? 'Disable' : 'Enable'} ${user.email}?`, user.enabled ? 'Disable' : 'Enable'))) return
  busy.value = true
  try {
    await updateUser(user.id, { enabled: !user.enabled })
    notify(user.enabled ? 'Account disabled':'Account enabled')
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
    <PageHeader title="Users" description="Operator accounts, their roles, and MFA status. Disable an account to prevent new sign-ins.">
      <template #actions><button v-if="auth.can('user:write')" :aria-expanded="adding" @click="adding=!adding;newPassword=''">{{ adding ? 'Cancel' : '+ Add user' }}</button></template>
    </PageHeader>
    <form v-if="adding && auth.can('user:write')" class="card add" @submit.prevent="addUser">
      <h3>Add user</h3>
      <div class="add-row">
        <label>Email<input v-model="newEmail" type="email" placeholder="email" autocomplete="off" required /></label>
        <label>Initial password<input v-model="newPassword" type="password" placeholder="password (12+ chars)" autocomplete="new-password" required /></label>
        <label>Role<select v-model="newRole">
          <option v-for="r in roles" :key="r.id" :value="r.name" :disabled="!mayGive(r.name)">{{ r.name }}</option>
        </select></label>
        <button type="submit" :disabled="busy">Create</button>
      </div>
    </form>

    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <input v-model="query" type="search" placeholder="Search users…" />
    <SavedFilters scope="security/Users" :filters="{q:query}" @apply="query=$event.q" />
    <Pager v-model:page="page" v-model:page-size="pageSize" :total="total" />
    <DataTable name="Users" :rows="users" :columns="['email','roles','enabled','mfa_confirmed']"
      :labels="{enabled:'Status', mfa_confirmed:'MFA'}" :actions="true" paged
      :error="error" :loading="loading" :empty="query ? 'No matching users.' : 'No users.'">
      <template #roles="{row}"><span v-for="r in row.roles" :key="r" class="badge">{{ r }}</span></template>
      <template #enabled="{row}"><span class="badge" :class="row.enabled ? 'badge-ok':'badge-off'">{{ row.enabled ? 'Active':'Disabled' }}</span></template>
      <template #mfa_confirmed="{row}"><span class="badge" :class="row.mfa_confirmed ? 'badge-ok':'badge-off'">{{ row.mfa_confirmed ? 'Enabled':'Off' }}</span></template>
      <template #actions="{row:u}">
        <button type="button" class="btn-ghost small" :aria-label="`API keys of ${u.email}`" @click="keysOf = u">API keys</button>
        <details v-if="auth.can('user:write') && mayManage(u)" class="user-actions">
          <summary :aria-label="'Manage '+u.email">Manage</summary>
          <div>
            <button type="button" class="btn-ghost small" :disabled="busy" @click="edit(u,false)">Edit roles</button>
            <button v-if="u.id !== auth.user?.id" type="button" class="btn-ghost small" :disabled="busy" @click="edit(u,true)">Reset password</button>
            <button type="button" class="btn-ghost small" :disabled="busy" @click="toggleEnabled(u)">{{ u.enabled ? 'Disable' : 'Enable' }}</button>
          </div>
        </details>
      </template>
    </DataTable>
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
      <div v-if="keysOf" class="drawer-scrim" @click="keysOf = null" />
      <aside v-if="keysOf" v-focus-trap="{ onClose: () => (keysOf = null) }"
        class="drawer keys" role="dialog" aria-modal="true" :aria-label="`API keys of ${keysOf.email}`">
        <h3>API keys of {{ keysOf.email }}</h3>
        <ApiKeyTable :user="keysOf.id" :readonly="!auth.can('user:write') || !mayManage(keysOf)" />
        <button type="button" class="btn-ghost" @click="keysOf = null">Close</button>
      </aside>
    </Teleport>
  </section>
</template>

<style scoped>
.keys {width:min(60rem,100vw)}
.keys>button {margin-top:1rem}
.role {display:flex; gap:.6rem; margin:.8rem 0;}
.user-actions summary {cursor:pointer;color:var(--color-brand-300);padding:.35rem}
.user-actions>div {display:grid;gap:.4rem}
.add {margin-bottom:1rem}
.add-row {display:flex;flex-wrap:wrap;gap:1rem;align-items:end}
.add-row label {flex:1 1 11rem}
</style>
