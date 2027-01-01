import { computed, reactive, watch } from 'vue'
import { useRoute, type LocationQuery, type RouteLocationRaw } from 'vue-router'
import { investigationPath, messageMode, messageViewLink, type MessageMode } from '../services/investigation'

const filters = reactive<Partial<Record<MessageMode, LocationQuery>>>({})
const filterLabels: Record<MessageMode, Record<string, string>> = {
  search: {
    sender: 'Sender', message_id: 'Message ID', submitted_by: 'SMTP login', source_address: 'Sending IP',
    vmta: 'VMTA', group: 'Group', provider: 'Provider', node: 'Node', response_code: 'Response code',
    attempts_min: 'Minimum attempts', attempts_max: 'Maximum attempts', config_version: 'Configuration version',
  },
  events: {
    q: 'Search text', kind: 'Event type', domain: 'Domain', source: 'VMTA',
    classification: 'Classification', rule: 'Routing rule', no_rule: 'No matching rule', cause: 'Cause',
  },
}

export function clearMessageViews() {
  delete filters.search
  delete filters.events
}

export function messageInvestigationLink(id: string): RouteLocationRaw {
  return { path: investigationPath(id), state: { irisFromMessageList: true } }
}

export function previousMessageView(): string | undefined {
  const { back, irisFromMessageList } = window.history.state ?? {}
  if (!irisFromMessageList || typeof back !== 'string') return
  const path = back.split(/[?#]/, 1)[0]
  return messageMode(path) ? back : undefined
}

export function useMessageViews() {
  const route = useRoute()
  watch(() => route.fullPath, () => {
    const mode = messageMode(route.path)
    if (mode) filters[mode] = { ...route.query }
  }, { immediate: true })

  function messageTab(path: string) {
    const from = messageMode(route.path)
    const target = messageMode(path)
    if (target && from && target !== from) return messageViewLink(target, route.query, filters[target] ?? {})
    return { path, query: target && target === from ? route.query : {} }
  }

  const retainedFilters = computed(() => {
    const current = messageMode(route.path)
    if (!current) return undefined
    const other = current === 'search' ? 'events' : 'search'
    const labels = Object.entries(filterLabels[other])
      .filter(([key]) => typeof filters[other]?.[key] === 'string' && filters[other]?.[key])
      .map(([, label]) => label)
    return labels.length ? { label: other === 'events' ? 'Live events' : 'Search', labels } : undefined
  })

  return { messageTab, retainedFilters }
}
