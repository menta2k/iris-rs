import { beforeEach, it, expect, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { useAuthStore } from '../src/stores/auth'
import PasswordForm from '../src/components/PasswordForm.vue'
import { RESOURCES } from '../src/pages/outbound/resources'
import ResourceActions from '../src/components/ResourceActions.vue'

beforeEach(() => setActivePinia(createPinia()))
it('requires credentials without changing optional signing secrets', () => {
  for (const spec of [RESOURCES.monitoringAccounts, RESOURCES.injectionCredentials]) {
    expect(spec.fields.find(f => f.key==='password')?.required).toBe(true)
  }
  expect(RESOURCES.inboundRoutes.fields.find(f => f.type==='password')?.required).toBeFalsy()
})
it('hides injection controls from readers', () => {
  useAuthStore().user={id:'a', email:'a',roles:[],permissions:['injection:read']}
  const w=mount(ResourceActions,{props:{spec:RESOURCES.injectionCredentials,row:{id:'b'},singular:'credential'}})
  expect(w.findAll('button')).toHaveLength(0)
})
it('preserves exact credentials, rejects blanks and shows errors inline',async()=>{
  const save=vi.fn().mockRejectedValueOnce(new Error('Incorrect current password'))
  const w=mount(PasswordForm,{props:{personal:true,save}})
  const [current,next]=w.findAll('input')
  await current.setValue('previous')
  await next.setValue('            ')
  await w.trigger('submit')
  expect(save).not.toHaveBeenCalled()
  await next.setValue('  Long passphrase ')
  await w.trigger('submit')
  await flushPromises()
  expect(save).toHaveBeenCalledWith('  Long passphrase ','previous')
  expect(w.text()).toContain('Incorrect current password')
  expect(next.element.value).toBe('')
})
