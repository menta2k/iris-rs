import { test, expect } from './admin-helper'

test('repeat seeding does not duplicate entries or apply live policy', async ({admin})=>{
  const writes:string[]=[]
  admin.on('request',req=>{ if(req.method()==='POST') writes.push(req.url()) })
  await admin.goto('/outbound/blueprints')
  const seed=admin.getByRole('button',{name:'Seed defaults'})
  await seed.click()
  await expect(admin.getByRole('status')).toContainText('created')
  await seed.click()
  await expect(admin.getByRole('status')).toContainText('0 created')
  expect(writes.some(url=>url.includes('/kumo-config/apply'))).toBe(false)
})
