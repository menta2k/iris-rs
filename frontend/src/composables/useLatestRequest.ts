import { getCurrentScope, onScopeDispose } from 'vue'

/** One owner per independent read. Even a transport ignoring abort cannot commit stale data. */
export function useLatestRequest() {
  let active: AbortController | undefined
  function cancel() {
    active?.abort()
    active = undefined
  }
  if (getCurrentScope()) onScopeDispose(cancel)
  function begin() {
    cancel()
    const request = new AbortController()
    active = request
    return { signal: request.signal, current: () => active === request }
  }
  return { begin, cancel }
}
