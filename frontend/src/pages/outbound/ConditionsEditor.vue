<script setup lang="ts">
/** One header must equal one value; a rule matches if any condition does. */
export interface Condition {
  header: string
  value: string
}

const conditions = defineModel<Condition[]>({ required: true })
defineEmits<{ blur: [] }>()

function add(): void {
  conditions.value = [...conditions.value, { header: 'X-Mail-Class', value: '' }]
}

function remove(index: number): void {
  conditions.value = conditions.value.filter((_, i) => i !== index)
}
</script>

<template>
  <div tabindex="-1" class="conditions">
    <div v-for="(c, i) in conditions" :key="i" class="condition-row">
      <input v-model="c.header" type="text" placeholder="Header (X-Mail-Class)" @blur="$emit('blur')" />
      <input v-model="c.value" type="text" placeholder="Value (bulk)" @blur="$emit('blur')" />
      <button type="button" class="btn-ghost small remove" aria-label="Remove condition" @click="remove(i)">
        ✕
      </button>
    </div>
    <button type="button" class="btn-ghost small add-cond" @click="add">+ condition</button>
  </div>
</template>

<style scoped>
.conditions {
  display: grid;
  gap: 0.5rem;
}
.condition-row {
  display: flex;
  gap: 0.5rem;
  align-items: center;
}
.condition-row input {
  flex: 1;
  min-width: 0;
}
.add-cond {
  justify-self: start;
}
.small {
  padding: 0.3rem 0.7rem !important;
  font-size: 0.75rem !important;
}
</style>
