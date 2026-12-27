<script setup lang="ts">
import { ref, watch } from 'vue'
import { question, actionLabel, finishConfirmation, notice } from '../services/feedback'
const dialog = ref<HTMLDialogElement>()
watch(question, value => {
  if (value) dialog.value?.showModal()
  else dialog.value?.close()
}, {flush:'post'})
</script>

<template>
  <dialog ref="dialog" aria-labelledby="confirm-title" aria-describedby="confirm-question"
    @cancel.prevent="finishConfirmation()">
    <h3 id="confirm-title">Confirm action</h3>
    <p id="confirm-question">{{ question }}</p>
    <footer>
      <button autofocus class="btn-ghost" @click="finishConfirmation()">Cancel</button>
      <button :class="{ 'btn-danger': /Delete|Disable|Remove|Stop|Bounce/.test(actionLabel) }"
        @click="finishConfirmation(true)">{{ actionLabel }}</button>
    </footer>
  </dialog>
  <div role="status" aria-live="polite" class="toast" v-show="notice">{{ notice }}</div>
</template>

<style scoped>
dialog,.toast {background:var(--color-surface);color:var(--color-ink);border:1px solid var(--color-line);border-radius:1rem;padding:1.5rem;box-shadow:0 20px 70px #0006}
dialog {width:min(27rem,92vw); margin:auto; overflow-wrap:anywhere;white-space:pre-line}
dialog::backdrop {background:#080d1bc9}
footer {display:flex;justify-content:flex-end;gap:.75rem;margin-top:1.5rem}
.toast {position:fixed;bottom:1rem;right:1rem;z-index:110;max-width:90vw;padding:1rem;border-left:4px solid var(--color-success);pointer-events:none}
</style>
