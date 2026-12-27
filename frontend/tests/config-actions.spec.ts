import {it,expect,vi,beforeEach} from 'vitest'
import {mount,flushPromises} from '@vue/test-utils'
import {createPinia,setActivePinia} from 'pinia'
import {useAuthStore} from '../src/stores/auth'
import {RESOURCES} from '../src/pages/outbound/resources'
import ResourceActions from '../src/components/ResourceActions.vue'

beforeEach(()=>{
  setActivePinia(createPinia())
  useAuthStore().user={id:'a',email:'a',roles:[],permissions:['*']}
})
it('exposes seed and retirement actions',()=>{
  expect(RESOURCES.blueprints.action?.path).toBe('/blueprints/seed')
  for(const key of ['classifications','eventProcessors','inboundRoutes']) expect(RESOURCES[key].deletable).toBe(true)
  expect(RESOURCES.eventProcessors.rowAction?.suffix).toBe('test')
})
it('confirms the named domain and patches only its stored state',async()=>{
  const send=vi.fn().mockResolvedValue(Response.json({data:{id:'d',enabled:false}}))
  vi.stubGlobal('fetch',send)
  const confirm=vi.spyOn(window,'confirm').mockReturnValueOnce(false).mockReturnValue(true)
  const w=mount(ResourceActions,{props:{row:{id:'d',domain:'a.test',enabled:true},spec:RESOURCES.dkim,singular:'domain'}})
  await w.get('button').trigger('click')
  expect(confirm).toHaveBeenCalledWith(expect.stringContaining('a.test'))
  expect(send).not.toHaveBeenCalled()
  await w.get('button').trigger('click')
  await flushPromises()
  expect(send).toHaveBeenCalledWith('/api/v1/dkim-domains/d/enabled',expect.objectContaining({method:'PATCH',body:'{"enabled":false}'}))
  expect(w.emitted('changed')).toHaveLength(1)
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})
