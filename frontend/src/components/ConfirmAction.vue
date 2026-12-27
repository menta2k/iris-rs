<script setup lang="ts">
import { ask } from '../services/feedback'
import { ref } from 'vue'

const props = defineProps<{ question?: string; run: () => Promise<unknown> }>()
const emit = defineEmits<{ done: [unknown]; failed: [unknown] }>()
const pending = ref(false)

async function submit() {
  if (pending.value) return
  pending.value = true
  try {
    if (props.question && !(await ask(props.question, props.question.split(" ")[0]))) return
    emit('done', await props.run())
  } catch (e) {
    emit('failed', e)
  } finally {
    pending.value = false
  }
}
</script>

<template>
  <button type="button" class="btn-ghost small" :disabled="pending" @click="submit">
    <slot />
  </button>
</template>
