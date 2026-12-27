<script setup lang="ts">
import { ref } from 'vue'
import { rotatePassword, setInjectionEnabled } from '../services/admin'
import PasswordForm from './PasswordForm.vue'
import ConfirmAction from './ConfirmAction.vue'

const props = defineProps<{ path: string; id: string; label: string; enabled: boolean }>()
const emit = defineEmits<{ changed: []; failed: [unknown] }>()
const open = ref(false)
function saved() {
  open.value = false
  emit('changed')
}
function rotate(password: string) {
  return rotatePassword(props.path, props.id, password)
}
</script>

<template>
  <button class="btn-ghost small" type="button" @click="open = true">Rotate password</button>
  <ConfirmAction
    v-if="path === '/injection-credentials'"
    :question="`${enabled ? 'Disable' : 'Enable'} injection access for ${label}?`"
    :run="() => setInjectionEnabled(id, !enabled)"
    @done="emit('changed')" @failed="emit('failed', $event)"
  >{{ enabled ? 'Disable' : 'Enable' }}</ConfirmAction>
  <Teleport to="body">
    <div v-if="open" class="drawer-scrim" @click="open = false" />
    <aside v-if="open" v-focus-trap="{ onClose: () => (open = false) }" class="drawer" role="dialog" aria-modal="true" aria-label="Rotate password">
      <h3>Rotate password for {{ label }}</h3>
      <PasswordForm credential :target="label" :save="rotate" @saved="saved" />
      <button type="button" class="btn-ghost" @click="open = false">Close</button>
    </aside>
  </Teleport>
</template>
