<script setup lang="ts">
import { useMessageViews } from '../composables/useMessageViews'
import { domainSection, normalizeDomainName } from '../services/domainInventory'
import { sourceId } from '../services/sendingIps'
import { messageMode } from '../services/investigation'
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import { destinationFor, tabAllowed, tabFor, tabLocation, type NavigationTab } from '../router/navigation'
import { useAuthStore } from '../stores/auth'

const route = useRoute()
const auth = useAuthStore()
const { messageTab, retainedFilters } = useMessageViews()
const destination = computed(() => destinationFor(route.path, route.query.view))
const tabs = computed(() => destination.value?.tabs.filter(tab => tabAllowed(tab, auth.can)) ?? [])
const current = computed(() => destination.value && tabFor(destination.value, route.path, route.query.view))
const domain = computed(() => normalizeDomainName(route.params.domain ?? route.query.domain))
const domainWorkspace = computed(() => destination.value?.label === 'Sending domains' || route.path === '/outbound/routing')
const sections = { Health: 'health', 'DKIM keys': 'keys', 'DNS checks': 'dns', 'DMARC reports': 'reports' } as const
function locationFor(tab: NavigationTab) {
  if (destination.value?.label === 'VMTAs & IPs') {
    const id = sourceId(route.params.id ?? route.query.vmta_id)
    if (id) return tab.path === '/outbound/sending-ips'
      ? { name: 'sending-source', params: { id } }
      : { path: tab.path, query: { vmta_id: id } }
  }
  if (messageMode(tab.path)) return messageTab(tab.path)
  if (destination.value?.label === 'Sending domains' && domain.value) {
    if (tab.label === 'Domains') return { path: tab.path, query: { domain: domain.value } }
    const section = sections[tab.label as keyof typeof sections]
    if (section) return domainSection(section, domain.value, auth.can, route.query.selector) ?? tabLocation(tab)
  }
  return tabLocation(tab)
}

</script>

<template>
  <div v-if="destination && tabs.length">
    <nav v-if="tabs.length > 1" class="view-links" :aria-label="destination.label + ' views'">
      <RouterLink v-for="tab in tabs" :key="tab.label" :to="locationFor(tab)" custom v-slot="{ href, navigate }">
        <a :href="href" :aria-current="tab === current ? 'page' : undefined" @click="navigate">{{ tab.label }}</a>
      </RouterLink>
    </nav>
    <div v-if="domain && domainWorkspace" class="domain-context">
      <strong>{{ domain }}</strong>
      <RouterLink v-if="route.path !== '/outbound/routing' && auth.can('routing:read')" :to="domainSection('routing', domain, auth.can)!">Sending rules</RouterLink>
      <RouterLink v-else-if="route.path === '/outbound/routing' && auth.can('dkim:read')" :to="domainSection('health', domain, auth.can)!">Domain health</RouterLink>
    </div>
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
.domain-context { display: flex; gap: .75rem; flex-wrap: wrap; margin-bottom: 1rem; overflow-wrap: anywhere; }
.filter-note { margin: -.75rem 0 1rem; color: var(--color-ink-soft); font-size: .8125rem; }
.parent-link { display: inline-block; margin-bottom: .75rem; }
</style>
