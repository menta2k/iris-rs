import type { RouteLocationRaw } from 'vue-router'
import { routeAllowed } from './navigation'

const targets = {
  recipient: ['/operations/messages', 'recipient'],
  message: ['/operations/messages'],
  ip: ['/outbound/sending-ips'],
  vmta: ['/outbound/vmtas', 'vmta'],
  domain: ['/domain-safety/health', 'domain'],
  provider: ['/providers', 'provider'],
  rule: ['/outbound/routing', 'rule'],
  version: ['/operations/config-history', 'version'],
  queue: ['/operations/queues', 'search'],
  incident: ['/operations/alerts'],
  cause: ['/operations/suppression-causes', 'cause'],
  node: ['/operations/cluster', 'node'],
} as const

/** Build links from recorded identifiers. Callers must verify historical identity. */
export function contextTarget(
  kind: keyof typeof targets,
  value: unknown,
  can: (permission: string) => boolean,
  available = true,
  node?: string,
): RouteLocationRaw | undefined {
  if (!available || (typeof value !== 'string' && typeof value !== 'number')) return
  const key = String(value).trim()
  if (!key || key.length > 512 || [...key].some(c => c.charCodeAt(0) < 32 || c.charCodeAt(0) === 127)) return
  if (kind === 'version' || kind === 'incident') {
    if (!/^[1-9]\d*$/.test(key) || !Number.isSafeInteger(Number(key))) return
  }
  if (key === '.' || key === '..') return
  const [base, query] = targets[kind]
  if (!routeAllowed(base, can)) return
  if (!query) return { path: base + '/' + encodeURIComponent(key) }
  return { path: base, query: { [query]: key, ...(kind === 'queue' && node ? { node } : {}) } }
}

const focusByEntry = new Map<number, { path: string; key: string }>()
let leavingFocus: { path: string; key: string } | undefined
let restoration: AbortController | undefined

export function clearReturnContext() {
  focusByEntry.clear()
  leavingFocus = undefined
  restoration?.abort()
}

export function captureReturnFocus(path: string) {
  restoration?.abort()
  const key = (document.activeElement as HTMLElement | null)?.dataset.returnFocus
  leavingFocus = key ? { path, key } : undefined
}

export function rememberReturnFocus(path: string) {
  const prior = window.history.state?.back
  const entry = window.history.state?.position
  if (leavingFocus?.path === path && prior === path && Number.isInteger(entry)) {
    focusByEntry.set(entry - 1, leavingFocus)
    if (focusByEntry.size > 100) {
      const oldest = focusByEntry.keys().next().value
      if (oldest !== undefined) focusByEntry.delete(oldest)
    }
  }
  leavingFocus = undefined
}

export function restoreReturnFocus(path: string): Promise<void> {
  const anchor = focusByEntry.get(window.history.state?.position)
  if (anchor?.path !== path) return Promise.resolve()
  const controller = new AbortController()
  restoration = controller
  return new Promise(resolve => {
    const observer = new MutationObserver(restore)
    const timeout = setTimeout(finish, 2000)
    controller.signal.addEventListener('abort', finish, { once: true })
    function finish() {
      clearTimeout(timeout)
      observer.disconnect()
      controller.signal.removeEventListener('abort', finish)
      resolve()
    }
    function restore() {
      const link = Array.from(document.querySelectorAll<HTMLElement>('[data-return-focus]'))
        .find(node => node.dataset.returnFocus === anchor?.key)
      if (!link) return
      link.focus({ preventScroll: true })
      finish()
    }
    observer.observe(document.body, { childList: true, subtree: true })
    restore()
  })
}
