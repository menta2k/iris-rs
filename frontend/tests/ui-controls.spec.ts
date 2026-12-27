import { mount, flushPromises } from '@vue/test-utils'
import { afterEach, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import DataTable from '../src/components/DataTable.vue'
import ActivityPanel from '../src/components/ActivityPanel.vue'
import SavedFilters, { clearFilters } from '../src/components/SavedFilters.vue'

afterEach(() => {
  vi.unstubAllGlobals()
  clearFilters()
})

it('sorts a copy, keeps a visible column and clears hidden sorting', async () => {
  const rows = [{id:10,name:'Ten'}, {id:2,name:'Two'}]
  const table = mount(DataTable, {props:{name:'Sample', rows, columns:['id','name'], interactive:true}})
  await table.get('th button').trigger('click')
  expect(table.get('tbody td').text()).toBe('2')
  expect(rows[0].id).toBe(10)
  await table.get('tbody tr').trigger('keydown.enter')
  expect(table.emitted('open')).toEqual([[rows[1]]])
  const boxes = table.findAll('input')
  await boxes[0].setValue(true)
  expect(table.classes()).toContain('compact')
  await boxes[1].setValue(false)
  expect(table.get('tbody td').text()).toBe('Ten')
  expect(boxes[2].attributes('disabled')).toBeDefined()
  expect(table.get('select').element.value).toBe('')
})

it('forgets saved search values when the session ends', async () => {
  const saved = mount(SavedFilters, {props:{scope:'mail', filters:{q:'user@example.org'}}})
  await saved.get('button').trigger('click')
  await saved.setProps({filters:{q:''}})
  expect(saved.get('select').text()).toContain('user@example.org')
  clearFilters()
  await flushPromises()
  expect(saved.text()).not.toContain('user@example.org')
})

it('compares finished messages across hourly periods and excludes deferrals from the delivery rate', async () => {
  setActivePinia(createPinia())
  const point = {delivered:8,bounced:1,expired:1,deferred:4,complained:0}
  vi.stubGlobal('fetch', vi.fn(async () => Response.json({
    end:'2026-03-01T04:00:00Z',
    data:[{...point,at:'2026-03-01T02:00:00Z',delivered:3},{...point,at:'2026-03-01T03:00:00Z'}],
  })))
  const panel = mount(ActivityPanel, {props:{hours:1,partial:false}})
  await flushPromises()
  expect(panel.get('.metric strong').text()).toBe('10')
  expect(panel.get('.metric small').text()).toBe('+5')
  expect(panel.findAll('.metric strong')[1].text()).toBe('80.00%')
  await panel.setProps({partial:true})
  expect(panel.get('.metric small').text()).toBe('No comparison')
})
