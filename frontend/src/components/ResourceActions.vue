<script setup lang="ts">
import CredentialActions from './CredentialActions.vue'
import { computed } from 'vue'
import { useAuthStore } from '../stores/auth'
import { apiFetch } from '../services/http'
import { deleteResource, setSigning } from '../services/outbound'
import type { ResourceSpec } from '../pages/outbound/resources'
import ConfirmAction from './ConfirmAction.vue'

type Row = Record<string, unknown>
const props = defineProps<{ spec: ResourceSpec; row: Row; singular: string }>()
const emit = defineEmits<{ edit: []; changed: [note?: {ok:boolean; text:string}]; failed: [unknown] }>()
const auth = useAuthStore()
const writable = computed(() => !props.spec.readOnly && auth.can(props.spec.writePermission))
const id = computed(() => encodeURIComponent(String(props.row.id ?? '')))
const label = computed(() => props.row.address ?? props.row.name ?? props.row.domain ?? props.row.username ?? id.value)
const action = computed(() => props.spec.rowAction)

async function execute() {
  const target = action.value!
  const reply = await apiFetch<{data?: Row}>(`${props.spec.path}/${id.value}/${target.suffix}`, {method:'POST'})
  return target.note?.(reply?.data ?? {})
}

function completed(note: unknown) {
  emit('changed', note as Awaited<ReturnType<typeof execute>>)
}
</script>

<template>
  <ConfirmAction
    v-if="id && writable && spec.signing"
    :question="`${row.enabled ? 'Disable' : 'Enable'} signing for ${label}?`"
    :run="() => setSigning(id, !row.enabled)"
    @done="emit('changed', { ok:true, text:'Signing settings saved. Review and apply the configuration.' })"
    @failed="emit('failed', $event)"
  >{{ row.enabled ? 'Disable' : 'Enable' }}</ConfirmAction>
  <CredentialActions v-if="writable && id && spec.credentials" :path="spec.path" :id="id" :enabled="!!row.enabled"
    :label="String(row.username || label)" @changed="emit('changed')" @failed="emit('failed', $event)" />
  <button v-if="writable && spec.editable" type="button" class="btn-ghost small" @click="emit('edit')">Edit</button>
  <ConfirmAction
    v-if="id && action && auth.can(action.permission) && !(action.doneKey && row[action.doneKey]) && (action.when?.(row) ?? true)"
    :question="action.confirm" :run="execute" @done="completed" @failed="emit('failed', $event)"
  >{{ action.label }}</ConfirmAction>
  <ConfirmAction
    v-if="id && writable && spec.deletable" class="danger"
    :question="`Delete ${singular} “${label}”? This cannot be undone.`"
    :run="() => deleteResource(spec.path, id)"
    @done="emit('changed', spec.path === '/inbound-routes' ? {ok:true, text:'Route deleted. Review and apply the configuration.'} : undefined)"
    @failed="emit('failed', $event)"
  >Delete</ConfirmAction>
</template>
