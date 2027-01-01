<script setup lang="ts">
import { useMessageViews } from '../composables/useMessageViews'
import { messageMode } from '../services/investigation'
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import { destinationFor, tabAllowed, tabFor, tabLocation } from '../router/navigation'
import { useAuthStore } from '../stores/auth'

const route = useRoute()
const auth = useAuthStore()
const { messageTab, retainedFilters } = useMessageViews()
const destination = computed(() => destinationFor(route.path, route.query.view))
const tabs = computed(() => destination.value?.tabs.filter(tab => tabAllowed(tab, auth.can)) ?? [])
const current = computed(() => destination.value && tabFor(destination.value, route.path, route.query.view))
</script>

<template>
  <div v-if="destination && tabs.length">
    <nav v-if="tabs.length > 1" class="view-links" :aria-label="destination.label + ' views'">
      <RouterLink v-for="tab in tabs" :key="tab.label" :to="messageMode(tab.path) ? messageTab(tab.path) : tabLocation(tab)" custom v-slot="{ href, navigate }">
        <a :href="href" :aria-current="tab === current ? 'page' : undefined" @click="navigate">{{ tab.label }}</a>
      </RouterLink>
    </nav>
    <p v-if="retainedFilters" class="filter-note">
      Filters kept in {{ retainedFilters.label }} · {{ retainedFilters.labels.join(', ') }}
    </p>
    <RouterLink v-if="current && current.path !== route.path" class="parent-link" :to="tabLocation(current)">
      {{ destination.label }} / {{ current.label }}
    </RouterLink>
  </div>
</template>

<style scoped>
.view-links { display: flex; gap: .25rem; overflow-x: auto; margin-bottom: 1.25rem; border-bottom: 1px solid var(--color-line); }
.view-links a { flex: none; padding: .5rem .75rem; white-space: nowrap; border-bottom: 2px solid transparent; }
.view-links a[aria-current] { border-color: currentColor; font-weight: 600; }
.filter-note { margin: -.75rem 0 1rem; color: var(--color-ink-soft); font-size: .8125rem; }
.parent-link { display: inline-block; margin-bottom: .75rem; }
</style>
