// Choices of a `select` that are loaded when the page opens.

import { apiFetch } from '../../services/http'
import type { OptionsSource, SelectOption } from './resources'

const LOADERS: Record<OptionsSource, () => Promise<SelectOption[]>> = {
  // Only clustered deployments have nodes; others answer 409.
  'cluster-nodes': async () => {
    const reply = await apiFetch<{ data: Array<{ node_id: string }> }>('/cluster/nodes')
    return reply.data.map((n) => ({ label: n.node_id, value: n.node_id }))
  },
  'monitoring-accounts': async () => {
    const reply = await apiFetch<{
      data: Array<{ id: string; username: string; host: string }>
    }>('/monitoring/accounts')
    return reply.data.map((a) => ({ label: `${a.username} (${a.host})`, value: a.id }))
  },
}

/** The choices, or none if they cannot be loaded. */
export async function loadOptions(source: OptionsSource): Promise<SelectOption[]> {
  try {
    return await LOADERS[source]()
  } catch {
    return []
  }
}
