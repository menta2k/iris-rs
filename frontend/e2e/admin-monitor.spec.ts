import { test, expect } from './admin-helper'

test('monitor thresholds survive reload without sending a test', async ({admin})=>{
  const sends:string[]=[]
  admin.on('request',req=>{if(req.url().endsWith('/system-monitor/test')) sends.push(req.url())})
  await admin.goto('/operations/console')
  const thresholds=admin.getByLabel('Thresholds (JSON)')
  const original=await thresholds.inputValue()
  await thresholds.fill(JSON.stringify({...JSON.parse(original), custom: 17}))
  await admin.getByText('Save monitor settings').click()
  await expect(admin.getByText('Monitor settings saved.')).toBeVisible()
  await admin.reload()
  await expect(thresholds).toHaveValue(/"custom": 17/)
  await thresholds.fill(original)
  await admin.getByText('Save monitor settings').click()
  await expect(admin.getByText('Monitor settings saved.')).toBeVisible()
  expect(sends).toHaveLength(0)
})
