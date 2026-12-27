import {it,expect,vi,beforeEach,afterEach} from 'vitest'
import {mount,flushPromises} from '@vue/test-utils'
import {createPinia,setActivePinia} from 'pinia'
import {useAuthStore} from '../src/stores/auth'
import SystemMonitor from '../src/components/SystemMonitor.vue'
import ReportEvidence from '../src/components/ReportEvidence.vue'

beforeEach(()=>{
  setActivePinia(createPinia())
  useAuthStore().user={id:'a',email:'a',roles:[],permissions:['*']}
})
afterEach(()=>{vi.unstubAllGlobals();vi.restoreAllMocks()})
it('never renders raw probe markup or an earlier selection',async()=>{
  let release!: (v:Response)=>void
  const late=new Promise<Response>(resolve=>{release=resolve})
  vi.stubGlobal('fetch',vi.fn(async (path:string)=>{
    if(path.endsWith('/events')) return Response.json({data:[]})
    if(path.includes('/first/')) return late
    return Response.json({data:{raw:'<img src=x>'}})
  }))
  const w=mount(ReportEvidence,{props:{probe:true,row:{id:'first'}},global:{stubs:{teleport:true}}})
  await w.setProps({row:{id:'second'}})
  await flushPromises()
  release(Response.json({data:{raw:'previous'}}))
  await flushPromises()
  expect(w.text()).toContain('<img src=x>')
  expect(w.find('img').exists()).toBe(false)
  expect(w.text()).not.toContain('previous')
  expect(w.text()).toContain('No events')
})
it('keeps unknown settings, rejects arrays and confirms channel tests',async()=>{
  const send=vi.fn().mockImplementationOnce(async()=>Response.json({data:{enabled:true,notify_email:'',thresholds:{custom:1}}}))
    .mockImplementationOnce(async()=>Response.json({data:{summary:'simulated',simulated:true}}))
  vi.stubGlobal('fetch',send)
  vi.spyOn(window,'confirm').mockReturnValueOnce(false).mockReturnValue(true)
  const w=mount(SystemMonitor)
  await flushPromises()
  expect(w.get('textarea').element.value).toContain('custom')
  await w.get('input[type=number]').setValue('42')
  expect(JSON.parse(w.get('textarea').element.value)).toEqual({custom:42})
  await w.get('textarea').setValue('[]')
  await w.get('form').trigger('submit')
  expect(w.get('[role=alert]').text()).toContain('object')
  const test=w.findAll('button').find(b=>b.text().includes('Test'))!
  await test.trigger('click')
  expect(send).toHaveBeenCalledTimes(1)
  await test.trigger('click')
  await flushPromises()
  expect(w.text()).toContain('simulated')
})
