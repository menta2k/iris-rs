import { flushPromises, mount } from '@vue/test-utils'
import { beforeEach, expect, it, vi } from 'vitest'
import BounceRulePreview from '../src/components/BounceRulePreview.vue'
import BounceTester from '../src/components/BounceTester.vue'
import { previewBounceRule, testBounceRules } from '../src/services/bounceRules'

vi.mock('../src/services/bounceRules', () => ({ testBounceRules: vi.fn(), previewBounceRule: vi.fn() }))
beforeEach(() => vi.resetAllMocks())

it('uses only the selected refusal and explains a watched threshold separately from the outcome', async () => {
  vi.mocked(testBounceRules).mockResolvedValue({
    cause: 'mailbox_full', cause_label: 'Mailbox full', rule: null, assigned_by: null,
    action: 'none', outcome: 'watch', summary: 'A final failure is judged as before.',
    explanation: 'No suppression.',
    effective: { action: 'none', threshold: null, ttl_secs: null, policy: { threshold: 3, period_secs: 3600, durations: [86400] } },
  })
  const tester = mount(BounceTester, { props: { response: '452 4.2.2 Mailbox full' } })
  expect(tester.get('textarea').element.value).toBe('452 4.2.2 Mailbox full')
  await tester.get('form').trigger('submit')
  await flushPromises()
  expect(testBounceRules).toHaveBeenCalledWith('452 4.2.2 Mailbox full', expect.any(AbortSignal))
  expect(tester.text()).toContain('Watch only')
  expect(tester.text()).toContain('3 failures')
  expect(tester.text()).toContain('No suppression')
  await tester.get('textarea').setValue('550 changed')
  expect(tester.text()).not.toContain('Watch only')
})

it('requires a draft pattern and invalidates the sampled result when the draft changes', async () => {
  const draft = { pattern: '', action: 'ignore' as const, note: '', enabled: true, min_attempts: 1, suppress_ttl: null }
  const preview = mount(BounceRulePreview, { props: { rule: draft } })
  expect(preview.get('button').attributes('disabled')).toBeDefined()
  expect(previewBounceRule).not.toHaveBeenCalled()

  vi.mocked(previewBounceRule).mockResolvedValue({ sampled: 2, changed: 1, unchanged: 1, cause_changed: 1, action_changed: 0 })
  const applied = { ...draft, pattern: 'mailbox full' }
  await preview.setProps({ rule: applied })
  await preview.get('button').trigger('click')
  await flushPromises()
  expect(previewBounceRule).toHaveBeenCalledWith({ ...applied, cause: null }, 7, undefined, expect.any(AbortSignal))
  expect(preview.get('[role=status]').text()).toContain('2 sampled · 1 changed · 1 unchanged')
  await preview.setProps({ rule: { ...applied, pattern: 'new pattern' } })
  expect(preview.find('[role=status]').exists()).toBe(false)
})
