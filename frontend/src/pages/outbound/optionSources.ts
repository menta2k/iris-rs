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
  // A rule names its target. If both have the same name, it means the group.
  'egress-targets': async () => {
    const named = async (path: string): Promise<Array<{ name: string; enabled: boolean }>> =>
      (await apiFetch<{ data: Array<{ name: string; enabled: boolean }> }>(path)).data
    const [groups, vmtas] = await Promise.all([named('/vmta-groups'), named('/vmtas')])
    const option = (group: string) => (t: { name: string; enabled: boolean }) => ({
      label: t.enabled ? t.name : `${t.name} (disabled)`,
      value: t.name,
      group,
    })
    return [
      ...groups.map(option('VMTA groups')),
      ...vmtas.filter((v) => !groups.some((g) => g.name === v.name)).map(option('Single VMTAs')),
    ]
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
