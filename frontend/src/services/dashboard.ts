// Dashboard statistics client. Mirrors the `/dashboard/stats` read model
// (crates/iris-core/src/repo.rs: DashboardStats).
import { apiFetch } from './http'

export interface LabeledCount {
  label: string
  count: number
}

export interface OutcomeBreakdown {
  label: string
  delivered: number
  bounced: number
  deferred: number
  total: number
}

export interface VolumeBucket {
  bucket: string
  delivered: number
  bounced: number
  other: number
}

export interface SizeBin {
  label: string
  max_bytes: number | null
  count: number
}

export interface DashboardStats {
  by_type: LabeledCount[]
  top_domains: OutcomeBreakdown[]
  by_vmta: OutcomeBreakdown[]
  by_classification: LabeledCount[]
  volume: VolumeBucket[]
  size_histogram: SizeBin[]
  avg_size_bytes: number
}

export async function fetchDashboardStats(): Promise<DashboardStats> {
  const reply = await apiFetch<{ data: DashboardStats }>('/dashboard/stats')
  return reply.data
}
