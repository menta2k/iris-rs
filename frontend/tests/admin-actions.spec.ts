import { it, expect, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import ConfirmAction from '../src/components/ConfirmAction.vue'
import { useLatestRequest } from '../src/composables/useLatestRequest'
import { apiFetch } from '../src/services/http'

it('cancels the previous read and ignores its outcome', () => {
  const requests = useLatestRequest()
  const first = requests.begin()
  const next = requests.begin()
  expect(first.signal.aborted).toBe(true)
  expect(first.current()).toBe(false)
  expect(next.current()).toBe(true)
  requests.cancel()
  expect(next.current()).toBe(false)
})

it('confirms once per outstanding action and accepts empty success', async () => {
  vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValue(true)
  vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(null, {status:204})))
  const run = vi.fn(() => apiFetch('/example', {method:'DELETE'}))
  const w = mount(ConfirmAction,{props:{question:'Delete example?',run}})
  await w.trigger('click')
  expect(run).not.toHaveBeenCalled()
  void w.trigger('click')
  await w.trigger('click')
  await flushPromises()
  expect(run).toHaveBeenCalledOnce()
  expect(w.emitted('done')).toHaveLength(1)
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})
