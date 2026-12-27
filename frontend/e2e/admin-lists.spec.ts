import { test, expect } from './admin-helper'

test('search resets a paged result and requests the entire filtered set', async ({admin})=>{
  await admin.route('**/api/v1/bounces*',async route=>{
    const params=new URL(route.request().url()).searchParams
    const page=Number(params.get('page') ?? 1)
    const all=Array.from({length:125},(_,i)=>({id:String(i),recipient:'mail-'+i+'@example.test'}))
    const hits=all.filter(r=>r.recipient.includes(params.get('q') ?? ''))
    await route.fulfill({json:{data:hits.slice((page-1)*50,page*50),meta:{total:hits.length,page,page_size:50}}})
  })
  await admin.goto('/operations/bounces')
  await admin.getByLabel('Next page').click()
  await expect(admin.getByText('mail-50@example.test')).toBeVisible()
  await admin.getByPlaceholder('Search bounces…').fill('mail-124')
  await expect(admin.getByText('mail-124@example.test')).toBeVisible()
  await expect(admin.locator('tbody tr')).toHaveCount(1)
})
