import { test, expect } from './admin-helper'
import { randomUUID } from 'node:crypto'

test.use({ trace:'off', screenshot:'off', video:'off' })
test('create, reset, change role and log in with the reset password',async({admin, browser})=>{
  const email = randomUUID()+'@example.test'
  const password = randomUUID()
  await admin.goto('/security/users')
  await admin.getByPlaceholder('email',{exact:true}).fill(email)
  await admin.getByPlaceholder(/12\+ chars/).fill(randomUUID())
  await admin.getByRole('button',{name:'Create'}).click()
  const row=admin.getByRole('row').filter({hasText:email})
  await row.getByText('Reset password').click()
  await admin.getByRole('dialog').getByLabel('New password').fill(password)
  admin.on('dialog', d=>d.accept())
  await admin.getByRole('dialog').getByText('Save password').click()
  await row.getByText('Edit roles').click()
  await admin.getByRole('dialog').getByLabel('operator',{exact:true}).check()
  await admin.getByText('Save roles').click()
  await expect(row).toContainText('operator')
  const page=await browser.newPage()
  await page.goto('/login')
  await page.getByLabel(/email/i).fill(email)
  await page.getByLabel(/password/i).fill(password)
  await page.getByRole('button',{name:/Continue/i}).click()
  await expect(page).toHaveURL(/\/$|\/dashboard/)
  await page.close()
})
