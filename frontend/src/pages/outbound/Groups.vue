<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { createResource, listResource } from '../../services/outbound'
import { useAuthStore } from '../../stores/auth'
import { ApiError } from '../../services/http'

interface Member {
  vmta_id: string
  vmta_name: string
  weight: number
}
interface Group {
  id: string
  name: string
  enabled: boolean
  members: Member[]
}
interface Vmta {
  id: string
  name: string
}

const auth = useAuthStore()
const groups = ref<Group[]>([])
const vmtas = ref<Vmta[]>([])
const error = ref('')
const form = reactive<{ name: string; members: { vmta_id: string; weight: number }[] }>({
  name: '',
  members: [],
})

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function refresh(): Promise<void> {
  error.value = ''
  try {
    groups.value = await listResource<Group>('/vmta-groups')
    vmtas.value = await listResource<Vmta>('/vmtas')
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

function addMemberRow(): void {
  form.members = [...form.members, { vmta_id: vmtas.value[0]?.id ?? '', weight: 1 }]
}

async function submit(): Promise<void> {
  error.value = ''
  try {
    await createResource('/vmta-groups', {
      name: form.name,
      members: form.members.filter((m) => m.vmta_id),
    })
    form.name = ''
    form.members = []
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

onMounted(refresh)
</script>

<template>
  <section>
    <h2>VMTA Groups</h2>
    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <ul class="card groups">
      <li v-for="g in groups" :key="g.id">
        <div class="group-head">
          <strong>{{ g.name }}</strong>
          <span :class="['badge', g.enabled ? 'badge-ok' : 'badge-off']">
            {{ g.enabled ? 'enabled' : 'disabled' }}
          </span>
        </div>
        <span class="members">
          {{ g.members.map((m) => `${m.vmta_name} ×${m.weight}`).join(', ') || 'no members' }}
        </span>
      </li>
      <li v-if="groups.length === 0" class="empty">No groups yet.</li>
    </ul>

    <form v-if="auth.can('vmta:write')" class="card add" @submit.prevent="submit">
      <h3>Add group</h3>
      <label>
        Name
        <input v-model="form.name" type="text" required />
      </label>
      <div v-for="(m, i) in form.members" :key="i" class="member-row">
        <select v-model="m.vmta_id">
          <option v-for="v in vmtas" :key="v.id" :value="v.id">{{ v.name }}</option>
        </select>
        <input v-model.number="m.weight" type="number" min="1" class="weight" />
      </div>
      <div class="actions">
        <button type="button" class="btn-ghost" @click="addMemberRow">+ member</button>
        <button type="submit">Create</button>
      </div>
    </form>
  </section>
</template>

<style scoped>
.groups {
  list-style: none;
  padding: 0.5rem 0;
  margin: 0;
}
.groups li {
  padding: 0.7rem 1.25rem;
  border-bottom: 1px solid var(--color-line);
}
.groups li:last-child {
  border-bottom: none;
}
.group-head {
  display: flex;
  align-items: center;
  gap: 0.6rem;
}
.members {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
.empty {
  color: var(--color-ink-faint);
}
.add {
  margin-top: 1.5rem;
  display: grid;
  gap: 0.75rem;
  max-width: 30rem;
}
.member-row {
  display: flex;
  gap: 0.5rem;
}
.weight {
  width: 6rem;
}
.actions {
  display: flex;
  gap: 0.5rem;
  justify-content: flex-end;
}
</style>
