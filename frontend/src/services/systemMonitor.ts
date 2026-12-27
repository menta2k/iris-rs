import { apiFetch } from './http'

export interface MonitorSettings {
  enabled: boolean
  notify_email: string
  thresholds: Record<string, unknown>
}

const path = '/system-monitor'
export const readMonitor = () => apiFetch<{data: MonitorSettings}>(path)
export const saveMonitor = (body: MonitorSettings) =>
  apiFetch<{data: MonitorSettings}>(path, {method:'PUT', body})
export const testChannels = () =>
  apiFetch<{data: {summary:string; simulated?:boolean}}>(path + '/test', {method:'POST'})
