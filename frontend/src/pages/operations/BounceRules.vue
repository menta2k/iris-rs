<script setup lang="ts">
import { ask } from '../../services/feedback'
import { computed, onMounted, ref } from 'vue'
import PageHeader from '../../components/PageHeader.vue'
import {
  createBounceRule,
  deleteBounceRule,
  fetchBounceRules,
  orderBounceRules,
  testBounceRules,
  updateBounceRule,
  type BounceRule,
  type BounceRuleBody,
  type RuleAction,
  type RuleTest,
} from '../../services/bounceRules'
import { ApiError } from '../../services/http'
import { CAUSE_LABELS } from '../../services/suppressionCauses'
import { useAuthStore } from '../../stores/auth'

const ACTIONS: Record<RuleAction, string> = {
  suppress: 'Suppress the address',
  soft: 'Count as an unclear failure',
  ignore: 'Do nothing',
  assign: 'Take it for a cause',
}
/** The causes a rule can give; their policies are on Suppression Causes. */
const CAUSES = CAUSE_LABELS
const DURATIONS = [
  { label: 'As in Global settings', secs: null },
  { label: '1 day', secs: 86_400 },
  { label: '7 days', secs: 604_800 },
  { label: '30 days', secs: 2_592_000 },
  { label: '1 year', secs: 31_536_000 },
]
const emptyForm = (): BounceRuleBody => ({
  pattern: '',
  note: '',
  action: 'suppress',
  min_attempts: 1,
  suppress_ttl: null,
  cause: null,
  enabled: true,
})

const auth = useAuthStore()
const writable = computed(() => auth.can('suppression:write'))
const rules = ref<BounceRule[] | null>(null)
const error = ref('')
const busy = ref(false)
/** The rule in the drawer; '' for a new one. */
const editing = ref<string | null>(null)
const form = ref(emptyForm())
const formError = ref('')
const answer = ref('')
const result = ref<RuleTest | null>(null)
const testError = ref('')

const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
/** A time set through the API need not be one of ours. */
const durations = computed(() => {
  const secs = form.value.suppress_ttl
  const known = DURATIONS.some((d) => d.secs === secs)
  return known ? DURATIONS : [...DURATIONS, { label: `${secs} seconds`, secs }]
})

function span(secs: number | null): string {
  if (secs === null) return 'as in Global settings'
  return `for ${(DURATIONS.find((d) => d.secs === secs)?.label ?? `${secs} seconds`)}`
}
function effect(rule: BounceRule): string {
  if (rule.action === 'assign') return `Cause: ${CAUSES[rule.cause ?? ''] ?? rule.cause}`
  if (rule.action !== 'suppress') return ACTIONS[rule.action]
  const after = rule.min_attempts > 1 ? `after ${rule.min_attempts} failures` : 'at once'
  return `Suppress ${after}, ${span(rule.suppress_ttl)}`
}

async function load(): Promise<void> {
  try {
    rules.value = await fetchBounceRules()
    error.value = ''
  } catch (e: unknown) {
    error.value = text(e)
  }
}
/** Do something, then show the rules as they are now, also after an error. */
async function change(what: () => Promise<unknown>): Promise<void> {
  busy.value = true
  let failed = ''
  try {
    await what()
  } catch (e: unknown) {
    failed = text(e)
  }
  await load()
  if (failed) error.value = failed
  result.value = null
  busy.value = false
}
function move(index: number, by: -1 | 1): Promise<void> {
  const ids = (rules.value ?? []).map((r) => r.id)
  const swapped = ids.map((id, i) => (i === index ? ids[index + by] : i === index + by ? ids[index] : id))
  return change(() => orderBounceRules(swapped))
}
async function remove(rule: BounceRule): Promise<void> {
  if (!(await ask(`Delete the rule "${rule.pattern}"? Addresses it has suppressed stay suppressed.`, 'Delete'))) return
  await change(() => deleteBounceRule(rule.id))
}
function edit(rule: BounceRule | null): void {
  const { pattern, note, action, min_attempts, suppress_ttl, enabled } = rule ?? emptyForm()
  form.value = { pattern, note, action, min_attempts, suppress_ttl, cause: rule?.cause ?? null, enabled }
  formError.value = ''
  editing.value = rule?.id ?? ''
}
async function save(): Promise<void> {
  busy.value = true
  formError.value = ''
  try {
    const body = { ...form.value, cause: form.value.action === 'assign' ? form.value.cause : null }
    if (editing.value) await updateBounceRule(editing.value, body)
    else await createBounceRule(body)
    editing.value = null
    result.value = null
    await load()
  } catch (e: unknown) {
    formError.value = text(e)
  } finally {
    busy.value = false
  }
}
async function test(): Promise<void> {
  testError.value = ''
  try {
    result.value = await testBounceRules(answer.value)
  } catch (e: unknown) {
    result.value = null
    testError.value = text(e)
  }
}
onMounted(load)
</script>

<template>
  <section>
    <PageHeader
      title="Bounce Rules"
      description="What a receiver's refusal means for the address. The first rule that matches decides; without one, Iris does."
    >
      <template #actions>
        <button v-if="writable" type="button" @click="edit(null)">Add rule</button>
      </template>
    </PageHeader>

    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="!rules && !error" class="soft">Loading rules…</p>
    <p v-else-if="rules && !rules.length" class="soft">There are no own rules, so Iris decides about every refusal.</p>
    <div v-else-if="rules" class="scroll">
      <table>
        <thead>
          <tr>
            <th scope="col">No.</th>
            <th scope="col">Answer contains</th>
            <th scope="col">What happens</th>
            <th scope="col">State</th>
            <th v-if="writable" scope="col"><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(r, i) in rules" :key="r.id" :class="{ hit: result?.rule?.id === r.id }">
            <td>{{ r.position }}</td>
            <td class="pattern"><code>{{ r.pattern }}</code><span v-if="r.note" class="soft sub">{{ r.note }}</span></td>
            <td>{{ effect(r) }}</td>
            <td>{{ r.enabled ? 'On' : 'Off' }}</td>
            <td v-if="writable" class="actions">
              <button type="button" class="btn-ghost" :disabled="busy || i === 0" :aria-label="`Move ${r.pattern} up`" @click="move(i, -1)">↑</button>
              <button type="button" class="btn-ghost" :disabled="busy || i === rules.length - 1" :aria-label="`Move ${r.pattern} down`" @click="move(i, 1)">↓</button>
              <button type="button" class="btn-ghost" :disabled="busy" @click="change(() => updateBounceRule(r.id, { enabled: !r.enabled }))">{{ r.enabled ? 'Turn off' : 'Turn on' }}</button>
              <button type="button" class="btn-ghost" @click="edit(r)">Edit</button>
              <button type="button" class="btn-ghost" :disabled="busy" @click="remove(r)">Delete</button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <div class="card">
      <h3>Try an answer</h3>
      <form @submit.prevent="test">
        <label>What the server answered <textarea v-model="answer" rows="2" required placeholder="552 5.2.2 Mailbox full" /></label>
        <button type="submit" :disabled="!answer.trim()">Test</button>
      </form>
      <p v-if="testError" class="error" role="alert">{{ testError }}</p>
      <p v-if="result" role="status">{{ result.summary || result.explanation }}</p>
    </div>

    <div class="card">
      <h3>What Iris decides by itself</h3>
      <ul>
        <li>Iris recognises the cause of a failure, and <router-link to="/operations/suppression-causes">Suppression Causes</router-link> says what happens for each.</li>
        <li>The receiver objects to the sender, for example a blocklisted IP: nothing happens to the address.</li>
        <li>A cause whose policy is off or only watched, and anything Iris does not recognise: counted, and suppressed after the number of failures in Global settings.</li>
      </ul>
      <p class="soft">A delivery sets the counts back to zero.</p>
    </div>

    <aside
      v-if="editing !== null"
      v-focus-trap="{ onClose: () => (editing = null) }"
      class="drawer"
      role="dialog"
      aria-modal="true"
      aria-labelledby="rule-title"
    >
      <h3 id="rule-title">{{ editing ? 'Edit rule' : 'Add rule' }}</h3>
      <form @submit.prevent="save">
        <label>
          Answer contains
          <input v-model="form.pattern" type="text" required minlength="3" maxlength="200" aria-describedby="pattern-help" />
        </label>
        <p id="pattern-help" class="soft">
          A status code such as <code>5.2.2</code> or <code>5.7.*</code>, a reply code such as
          <code>552</code>, or words such as <code>mailbox full</code>.
        </p>
        <label>
          What happens
          <select v-model="form.action">
            <option v-for="(name, value) in ACTIONS" :key="value" :value="value">{{ name }}</option>
          </select>
        </label>
        <template v-if="form.action === 'assign'">
          <label>
            Which cause
            <select v-model="form.cause" name="cause" required>
              <option v-for="(name, value) in CAUSES" :key="value" :value="value">{{ name }}</option>
            </select>
          </label>
          <p class="soft">What then happens is the policy of that cause, on Suppression Causes.</p>
        </template>
        <template v-if="form.action === 'suppress'">
          <label>After how many failures <input v-model.number="form.min_attempts" type="number" min="1" max="100" required /></label>
          <label>
            How long
            <select v-model="form.suppress_ttl">
              <option v-for="d in durations" :key="String(d.secs)" :value="d.secs">{{ d.label }}</option>
            </select>
          </label>
        </template>
        <label>Note <input v-model="form.note" type="text" maxlength="200" /></label>
        <label class="check"><input v-model="form.enabled" type="checkbox" /> On</label>
        <p v-if="formError" class="error" role="alert">{{ formError }}</p>
        <div class="buttons">
          <button type="submit" :disabled="busy">Save</button>
          <button type="button" class="btn-ghost" @click="editing = null">Cancel</button>
        </div>
      </form>
    </aside>
  </section>
</template>

<style scoped>
.scroll {
  position: relative; /* keeps the hidden labels inside */
  overflow-x: auto;
  margin-bottom: 1.5rem;
}
table {
  width: 100%;
}
.pattern {
  min-width: 10rem;
  overflow-wrap: anywhere;
}
.actions {
  white-space: nowrap;
  text-align: right;
}
.hit {
  background: var(--color-surface-hover, rgba(115, 103, 240, 0.06));
}
.card {
  margin-bottom: 1.5rem;
}
.card h3 {
  margin-top: 0;
}
.sub {
  display: block;
}
.check {
  display: flex;
  gap: 0.5rem;
  align-items: center;
}
.check input {
  width: auto;
}
.soft {
  color: var(--color-text-muted, #64748b);
  font-size: 0.85rem;
}
</style>
