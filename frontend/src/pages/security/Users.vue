<script setup lang="ts">
import { onMounted, ref } from 'vue'
import {
  createUser,
  listRoles,
  listUsers,
  updateUser,
  type Role,
  type User,
} from '../../services/admin'
import { useAuthStore } from '../../stores/auth'
import { ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'

const auth = useAuthStore()
const users = ref<User[]>([])
const roles = ref<Role[]>([])
const error = ref('')

const newEmail = ref('')
const newPassword = ref('')
const newRole = ref('viewer')

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function refresh(): Promise<void> {
  error.value = ''
  try {
    const [u, r] = await Promise.all([listUsers(), listRoles()])
    users.value = u.data
    roles.value = r
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

async function addUser(): Promise<void> {
  error.value = ''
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
  }
}

async function toggleEnabled(user: User): Promise<void> {
  error.value = ''
  try {
    await updateUser(user.id, { enabled: !user.enabled })
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

onMounted(refresh)
</script>

<template>
  <section>
    <PageHeader title="Users" description="Operator accounts, their roles, and MFA status. Disable an account to revoke access." />
    <p v-if="error" class="error" role="alert">{{ error }}</p>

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
              <button type="button" class="btn-ghost small" @click="toggleEnabled(u)">
                {{ u.enabled ? 'Disable' : 'Enable' }}
              </button>
            </td>
          </tr>
          <tr v-if="users.length === 0">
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
          <option v-for="r in roles" :key="r.id" :value="r.name">{{ r.name }}</option>
        </select>
        <button type="submit">Create</button>
      </div>
    </form>
  </section>
</template>

<style scoped>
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
