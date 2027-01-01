<script setup lang="ts">
import { useRoute } from 'vue-router'
import { groupsForSource, sourceId, type SourceGroup } from '../../services/sendingIps'
import { computed, nextTick, onMounted, onUnmounted, reactive, ref } from 'vue'
import { createResource, listResource, updateResource } from '../../services/outbound'
import { useAuthStore } from '../../stores/auth'
import { ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'

interface Vmta {
  id: string
  name: string
}
interface MemberDraft {
  vmta_id: string
  weight: number
}

const auth = useAuthStore()
const groups = ref<SourceGroup[]>([])
const route = useRoute()
const scoped = computed(() => 'vmta_id' in route.query)
const shown = computed(() => scoped.value ? groupsForSource(groups.value, sourceId(route.query.vmta_id)) : groups.value)
const loaded = ref(false)
const vmtas = ref<Vmta[]>([])
const error = ref('')
const showDrawer = ref(false)
/** Group id being edited; null means create mode. */
const editingId = ref<string | null>(null)
const formErrorRef = ref<HTMLElement | null>(null)

const form = reactive<{ name: string; enabled: boolean; members: MemberDraft[] }>({
  name: '',
  enabled: true,
  members: [],
})

const canWrite = computed(() => auth.can('vmta:write'))

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function refresh(): Promise<void> {
  error.value = ''
  try {
    groups.value = await listResource<SourceGroup>('/vmta-groups')
    loaded.value = true
    vmtas.value = await listResource<Vmta>('/vmtas')
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

function resetForm(): void {
  form.name = ''
  form.enabled = true
  form.members = []
}

function openCreate(): void {
  editingId.value = null
  resetForm()
  showDrawer.value = true
}

function openEdit(g: SourceGroup): void {
  editingId.value = g.id
  form.name = g.name
  form.enabled = g.enabled
  // Copy into editable drafts (vmta_id + weight); names are resolved on display.
  form.members = g.members.map((m) => ({ vmta_id: m.vmta_id, weight: m.weight }))
  showDrawer.value = true
}

function addMemberRow(): void {
  form.members = [...form.members, { vmta_id: vmtas.value[0]?.id ?? '', weight: 1 }]
}

function removeMemberRow(i: number): void {
  form.members = form.members.filter((_, idx) => idx !== i)
}

async function submit(): Promise<void> {
  error.value = ''
  try {
    const body = {
      name: form.name,
      enabled: form.enabled,
      members: form.members
        .filter((m) => m.vmta_id)
        .map((m) => ({ vmta_id: m.vmta_id, weight: Number(m.weight) || 1 })),
    }
    if (editingId.value) {
      await updateResource('/vmta-groups', editingId.value, body)
    } else {
      await createResource('/vmta-groups', body)
    }
    showDrawer.value = false
    editingId.value = null
    resetForm()
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
    await nextTick()
    formErrorRef.value?.focus()
  }
}

function onKey(e: KeyboardEvent): void {
  if (e.key === 'Escape') showDrawer.value = false
}
onMounted(() => {
  window.addEventListener('keydown', onKey)
  void refresh()
})
onUnmounted(() => window.removeEventListener('keydown', onKey))
</script>

<template>
  <section>
    <PageHeader
      title="VMTA Groups"
      description="Egress pools — a weighted set of VMTAs. Edit a group to add or remove members and tune their weights."
    >
      <template #actions>
        <button v-if="canWrite" type="button" @click="openCreate">+ New group</button>
      </template>
    </PageHeader>

    <p v-if="error && !showDrawer" class="error" role="alert">{{ error }}</p>

    <p v-if="scoped"><RouterLink to="/outbound/groups">All groups</RouterLink></p>
    <p v-if="!loaded && !error" role="status">Loading groups…</p>
    <ul v-else-if="shown.length" class="card groups">
      <li v-for="g in shown" :key="g.id">
        <div class="group-row">
          <div class="group-main">
            <div class="group-head">
              <strong>{{ g.name }}</strong>
              <span :class="['badge', g.enabled ? 'badge-ok' : 'badge-off']">
                {{ g.enabled ? 'enabled' : 'disabled' }}
              </span>
            </div>
            <span class="members">
              <template v-for="(m, index) in g.members" :key="m.vmta_id">
                <template v-if="index">, </template>
                <RouterLink :to="{ name: 'sending-source', params: { id: m.vmta_id } }">{{ m.vmta_name }}</RouterLink> ×{{ m.weight }}
              </template>
              <template v-if="!g.members.length">No members</template>
            </span>
          </div>
          <button v-if="canWrite" type="button" class="btn-ghost small" @click="openEdit(g)">
            Edit
          </button>
        </div>
      </li>
    </ul>
    <p v-else-if="loaded" class="empty" role="status">
      {{ scoped ? 'No groups contain the selected VMTA.' : 'No groups yet.' }}
    </p>

    <Teleport to="body">
      <div v-if="canWrite && showDrawer" class="drawer-scrim" @click="showDrawer = false" />
      <aside
        v-if="canWrite && showDrawer"
        v-focus-trap="{ onClose: () => (showDrawer = false) }"
        class="drawer"
        role="dialog"
        aria-modal="true"
        :aria-label="`${editingId ? 'Edit' : 'New'} group`"
      >
        <div class="drawer-head">
          <h3>{{ editingId ? 'Edit' : 'New' }} group</h3>
          <button type="button" class="btn-ghost close" aria-label="Close" @click="showDrawer = false">
            ✕
          </button>
        </div>
        <form class="drawer-body" @submit.prevent="submit">
          <p v-if="error" ref="formErrorRef" class="error drawer-error" role="alert" tabindex="-1">
            {{ error }}
          </p>
          <div class="fields">
            <label>
              <span>Name</span>
              <input v-model="form.name" type="text" required />
            </label>
            <label class="inline">
              <input v-model="form.enabled" type="checkbox" />
              <span>Enabled</span>
            </label>

            <div class="members-editor">
              <span class="members-label">Members (VMTA × weight)</span>
              <p v-if="vmtas.length === 0" class="hint">
                No VMTAs exist yet — create a VMTA first, then add it here.
              </p>
              <div v-for="(m, i) in form.members" :key="i" class="member-row">
                <select v-model="m.vmta_id">
                  <option v-for="v in vmtas" :key="v.id" :value="v.id">{{ v.name }}</option>
                </select>
                <input v-model.number="m.weight" type="number" min="1" class="weight" />
                <button
                  type="button"
                  class="btn-ghost small remove"
                  aria-label="Remove member"
                  @click="removeMemberRow(i)"
                >
                  ✕
                </button>
              </div>
              <button
                type="button"
                class="btn-ghost small add-member"
                :disabled="vmtas.length === 0"
                @click="addMemberRow"
              >
                + member
              </button>
            </div>
          </div>
          <div class="drawer-foot">
            <button type="button" class="btn-ghost" @click="showDrawer = false">Cancel</button>
            <button type="submit">{{ editingId ? 'Save' : 'Create' }} group</button>
          </div>
        </form>
      </aside>
    </Teleport>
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
.group-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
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
.small {
  padding: 0.3rem 0.7rem !important;
  font-size: 0.75rem !important;
}

/* Members editor inside the drawer */
.members-editor {
  display: grid;
  gap: 0.5rem;
}
.members-label {
  font-weight: 600;
  font-size: 0.8125rem;
}
.hint {
  color: var(--color-ink-faint);
  font-size: 0.8125rem;
  margin: 0;
}
.member-row {
  display: flex;
  gap: 0.5rem;
  align-items: center;
}
.member-row select {
  flex: 1;
}
.weight {
  width: 5rem;
}
.remove {
  line-height: 1;
}
.add-member {
  justify-self: start;
}

/* Right-side drawer (matches the generic CRUD pattern). */
.drawer-scrim {
  position: fixed;
  inset: 0;
  background: rgb(0 0 0 / 0.5);
  z-index: 40;
}
.drawer {
  position: fixed;
  top: 0;
  right: 0;
  height: 100%;
  width: 30rem;
  max-width: 92vw;
  background: var(--color-surface);
  border-left: 1px solid var(--color-line);
  box-shadow: -8px 0 28px rgb(0 0 0 / 0.45);
  z-index: 41;
  display: flex;
  flex-direction: column;
  animation: drawer-in 0.18s ease-out;
}
@keyframes drawer-in {
  from {
    transform: translateX(100%);
  }
  to {
    transform: translateX(0);
  }
}
@media (prefers-reduced-motion: reduce) {
  .drawer {
    animation: none;
  }
}
.drawer-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
  padding: 1.1rem 1.25rem;
  border-bottom: 1px solid var(--color-line);
}
.drawer-head h3 {
  margin: 0;
}
.close {
  padding: 0.3rem 0.55rem !important;
  line-height: 1;
}
.drawer-error {
  margin: 1rem 1.25rem 0;
}
.drawer-error:focus {
  outline: 2px solid var(--color-danger);
  outline-offset: 2px;
}
.drawer-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
}
.fields {
  flex: 1;
  display: grid;
  gap: 1rem;
  align-content: start;
  padding: 1.25rem;
}
.fields label {
  display: grid;
  gap: 0.3rem;
}
.fields label.inline {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}
.drawer-foot {
  position: sticky;
  bottom: 0;
  display: flex;
  justify-content: flex-end;
  gap: 0.5rem;
  padding: 1rem 1.25rem;
  background: var(--color-surface);
  border-top: 1px solid var(--color-line);
}
</style>
