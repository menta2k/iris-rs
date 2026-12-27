import { it, expect, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { usePagedList } from '../src/composables/usePagedList'
import Audit from '../src/pages/security/Audit.vue'

it('rejects late reads, corrects the last page and resets search', async () => {
  vi.useFakeTimers()
  let complete!: (data: {data:string[]}) => void
  const get = vi.fn().mockImplementationOnce(() => new Promise(resolve => {complete=resolve}))
    .mockResolvedValue({data:['current'],meta:{total:1}})
  const list=usePagedList(get)
  const previous=list.refresh()
  list.page.value=3
  await flushPromises()
  expect(list.page.value).toBe(1)
  expect(get).toHaveBeenCalledTimes(3)
  complete({data:['old']})
  await previous
  expect(list.rows.value).toEqual(['current'])
  list.query.value='  100%_  '
  await vi.advanceTimersByTimeAsync(300)
  expect(get.mock.calls.at(-1)?.[0]).toMatchObject({q:'100%_',page:1})
  vi.useRealTimers()
})

it('shows selected audit detail as inert text',async()=>{
  setActivePinia(createPinia())
  vi.stubGlobal('fetch',vi.fn().mockResolvedValue(Response.json({data:[{id:'a',detail:{label:'<b>safe</b>'}}],meta:{total:1}})))
  const w=mount(Audit)
  await flushPromises()
  await w.get('summary').trigger('click')
  expect(w.get('pre').text()).toContain('<b>safe</b>')
  expect(w.find('pre b').exists()).toBe(false)
  vi.unstubAllGlobals()
})
