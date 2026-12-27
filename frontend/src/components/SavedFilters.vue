<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { notify } from '../services/feedback'
const props = defineProps<{scope:string; filters:Record<string,string>}>()
const emit = defineEmits<{apply:[value:Record<string,string>]}>()
// Filters can contain addresses. Keep them in memory for the active session only.
const list = computed(()=>saved.value[props.scope] ?? [])
const current = ref('')
watch(()=>props.scope,()=>{current.value=''})
function save() {
  const snapshot = {...props.filters}
  if (!Object.values(snapshot).some(Boolean)) return
  const label = Object.values(snapshot).filter(Boolean).join(' · ')
  saved.value[props.scope] = [{label,snapshot}, ...list.value.filter(x=>x.label!==label)].slice(0,10)
  current.value=label
  notify('Filter saved for this session')
}
function apply() {
  const selected=list.value.find(x=>x.label===current.value)
  if (selected) emit('apply', {...selected.snapshot})
}
function remove() {
  saved.value[props.scope]=list.value.filter(x=>x.label!==current.value)
  current.value=''
}
</script>
<script lang="ts">
import { ref as sharedRef } from 'vue'
const saved = sharedRef<Record<string,{label:string;snapshot:Record<string,string>}[]>>({})
export function clearFilters() { saved.value={} }
</script>
<template>
  <div v-if="list.length || Object.values(filters).some(Boolean)" class="saved">
    <select v-if="list.length" v-model="current" aria-label="Saved filters" @change="apply">
      <option value="">Saved filters</option>
      <option v-for="item in list" :key="item.label" :value="item.label">{{item.label}}</option>
    </select>
    <button v-if="Object.values(filters).some(Boolean)" type="button" class="btn-ghost small" @click="save">Save filter</button>
    <button v-if="current" type="button" class="btn-ghost small" @click="remove">Forget filter</button>
  </div>
</template>
<style scoped>
.saved {display:flex;gap:.5rem;flex-wrap:wrap;margin:.6rem 0}
select {width:auto;max-width:min(20rem,100%)}
</style>
