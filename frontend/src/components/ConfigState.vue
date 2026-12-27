<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { configStatus, type KumoStatus } from '../services/outbound'
const route = useRoute()
const status = ref<KumoStatus>()
let generation=0
let timer: ReturnType<typeof setTimeout>
async function load() {
  const turn=++generation
  try {
    const reply=await configStatus()
    if (turn===generation) status.value=reply.data
  } catch {
    if (turn===generation) status.value=undefined
  }
}
function changed() {
  clearTimeout(timer)
  timer=setTimeout(load,300)
}
watch(()=>route.path,changed)
onMounted(()=>{
  void load()
  window.addEventListener('iris:configuration',changed)
})
onUnmounted(()=>{
  clearTimeout(timer)
  window.removeEventListener('iris:configuration',changed)
})
</script>
<template>
  <router-link v-if="status" to="/operations/kumo-config" class="badge"
    :class="!status.valid ? 'badge-bad' : status.drift || status.behind?.length ? 'badge-warn' : 'badge-ok'">
    {{ !status.valid ? 'Invalid policy' : status.drift ? 'Policy pending' : status.behind?.length ? 'Nodes behind' : 'Policy in sync' }}
  </router-link>
</template>
