<script setup lang="ts">
import { computed } from 'vue'
import { useAuthStore } from '../stores/auth'
import {
  DECISION,
  compareSources,
  sharePercent,
  sourceDetails,
  targetName,
  type RunReply,
  type Simulation,
} from '../services/simulator'

const props = defineProps<{ reply: RunReply }>()
const auth = useAuthStore()

const originNames = {
  rule: 'Matched rule', default: 'Default route', server_default: 'Server default address',
  inbound: 'Inbound route', unknown: 'Route evidence unavailable',
}
const selectionNames = {
  possible: 'The selected source is a possible candidate.',
  excluded: 'The selected source is excluded from this route.',
  unknown: 'The selected source cannot be determined with this context.',
  unavailable: 'The selected source is unavailable in this configuration.',
}
const sourceChanges = computed(() => {
  const [before, after] = props.reply.results
  return before?.result && after?.result ? compareSources(before.result.sources, after.result.sources) : []
})

/** Label, the fields it covers, and its text lines. */
type Row = [string, string[], (r: Simulation) => string[]]
const one = (text: string | null): string[] => (text ? [text] : [])

const ROWS: Row[] = [
  ['Listener', ['listener'], (r) => one(r.listener)],
  ['Inbound route', ['route', 'destination'], (r) => one([r.route, r.destination].filter(Boolean).join(' → '))],
  ['Queue', ['queue'], (r) => one(r.queue)],
  ['VMTA group', ['pool'], (r) => one(r.pool)],
  [
    'Possible sending sources',
    ['sources'],
    (r) => r.sources.map((s) => [`${s.name}${s.ip ? ` (${s.ip})` : ''}: ${sharePercent(s.share)}`, sourceDetails(s)].filter(Boolean).join(', ')),
  ],
  ['DKIM signatures', ['signatures'], (r) => r.signatures.map((s) => `${s.domain}, selector ${s.selector}`)],
  ['Sender becomes', ['sender_after'], (r) => one(r.sender_after)],
  ['Headers added', ['headers_added'], (r) => r.headers_added.map((h) => `${h.name}: ${h.value}`)],
  ['Unknown functions', ['unknown'], (r) => r.unknown],
]

const compared = computed(() => props.reply.results.length > 1)
const same = computed(() => props.reply.results.every((r) => r.result) && !props.reply.differences.length)
const differs = (fields: string[]): boolean => fields.some((f) => props.reply.differences.includes(f))
/** Without rows that are empty everywhere. */
const rows = computed(() =>
  ROWS.map(([label, fields, lines]) => ({
    label,
    differs: differs(fields),
    cells: props.reply.results.map((r) => (r.result ? lines(r.result) : [])),
  })).filter((row) => row.cells.some((c) => c.length)),
)
</script>

<template>
  <section class="card result" aria-labelledby="delivery-result-title" aria-live="polite">
    <h3 id="delivery-result-title">Delivery policy result</h3>
    <p v-if="reply.observations?.suppressed_now !== null && reply.observations?.suppressed_now !== undefined" class="soft">
      Current observation · {{ reply.observations.suppressed_now ? 'Recipient is suppressed' : 'No current suppression found' }}.
      This observation is separate from the simulated revisions.
    </p>
    <p v-if="compared && same" class="soft">Both configurations do the same with this message.</p>
    <div class="scroll">
      <table>
        <thead>
          <tr>
            <th scope="col"><span class="sr-only">What</span></th>
            <th v-for="(r, i) in reply.results" :key="i" scope="col">
              {{ targetName(r.target) }}
              <RouterLink v-if="r.evidence?.version && auth.can('vmta:read')"
                class="line" :to="{ path: '/operations/config-history', query: { version: r.evidence.version } }">Version {{ r.evidence.version }}</RouterLink>
              <span v-if="r.revision" class="line soft" :title="r.revision">{{ r.revision.slice(0, 12) }}</span>
              <span v-if="r.evidence?.node" class="line soft">Node {{ r.evidence.node }}</span>
            </th>
          </tr>
        </thead>
        <tbody>
          <tr :class="{ differs: differs(['decision', 'code', 'text']) }">
            <th scope="row">
              Decision <span v-if="differs(['decision', 'code', 'text'])" class="mark">differs</span>
            </th>
            <td v-for="(r, i) in reply.results" :key="i">
              <template v-if="r.result">
                <span :class="['badge', DECISION[r.result.decision][1]]">{{ DECISION[r.result.decision][0] }}</span>
                <span v-if="r.result.text" class="line">{{ r.result.code }} {{ r.result.text }}</span>
              </template>
              <span v-else class="soft">{{ reply.observations ? 'No applied policy was recorded for this scope.' : 'Nothing was applied yet.' }}</span>
            </td>
          </tr>
          <tr v-if="reply.results.some(r => r.evidence)" :class="{ differs: differs(['routing']) }">
            <th scope="row">Routing evidence <span v-if="differs(['routing'])" class="mark">differs</span></th>
            <td v-for="(r, i) in reply.results" :key="i">
              <template v-if="r.evidence">
                <strong>{{ originNames[r.evidence.route_origin] }}</strong>
                <RouterLink v-if="r.evidence.rule_id && r.evidence.rule_name && auth.can('routing:read')" class="line"
                  :to="{ path: '/outbound/routing', query: { rule_id: r.evidence.rule_id } }">{{ r.evidence.rule_name }}</RouterLink>
                <span v-else-if="r.evidence.rule_name" class="line">{{ r.evidence.rule_name }}</span>
                <span v-if="r.evidence.missing_headers.length" class="line">
                  Missing routing context · {{ r.evidence.missing_headers.join(', ') }}. Routing may change if these headers are supplied.
                </span>
                <span v-if="r.evidence.source_selection" class="line">{{ selectionNames[r.evidence.source_selection] }}</span>
                <span v-if="r.evidence.shaping" class="line">Traffic shaping is configured. Live shaping rates and TLS are unavailable in simulation.</span>
                <span v-else-if="r.result?.sources.some(source => source.limits.length)" class="line soft">Limits are from simulated policy.</span>
              </template>
            </td>
          </tr>
          <tr v-for="row in rows" :key="row.label" :class="{ differs: row.differs }">
            <th scope="row">{{ row.label }} <span v-if="row.differs" class="mark">differs</span></th>
            <td v-for="(cell, i) in row.cells" :key="i">
              <span v-for="line in cell" :key="line" class="line">{{ line }}</span>
              <span v-if="!cell.length" class="soft">—</span>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
    <section v-if="sourceChanges.length" aria-labelledby="candidate-changes-title">
      <h3 id="candidate-changes-title">Changes by sending source</h3>
      <ul class="source-changes">
        <li v-for="change in sourceChanges" :key="change.name + change.field">
          {{ change.name }} · {{ change.field }} · {{ change.before }} → {{ change.after }}
        </li>
      </ul>
    </section>
    <h3>Why</h3>
    <div class="steps">
      <template v-for="(r, i) in reply.results" :key="i">
        <section v-if="r.result && (i === 0 || !same)">
          <h4 v-if="compared && !same">{{ targetName(r.target) }}</h4>
          <ol>
            <li v-for="(step, n) in r.result.steps" :key="n">{{ step.text }}</li>
          </ol>
        </section>
      </template>
    </div>
  </section>
</template>

<style scoped>
.source-changes { margin: .4rem 0 0 1.15rem; list-style: disc; }
.result {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 0.75rem;
}
h3,
h4,
p {
  margin: 0;
}
.scroll {
  position: relative; /* keeps the hidden label inside */
  overflow-x: auto;
}
table {
  width: 100%;
}
td {
  min-width: 11rem;
  vertical-align: top;
  overflow-wrap: anywhere;
}
tbody th {
  width: 10rem;
  padding: 0.7rem 0.85rem;
  border-bottom: 1px solid var(--color-line);
  font-size: 0.875rem;
  vertical-align: top;
  text-align: left;
}
.differs {
  background: var(--color-line);
}
.mark {
  display: block;
  font-size: 0.75rem;
  font-weight: 600;
}
.line {
  display: block;
}
.steps {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(18rem, 100%), 1fr));
  gap: 1rem 2rem;
}
ol {
  font-size: 0.875rem;
  display: grid;
  gap: 0.35rem;
  margin: 0.4rem 0 0;
  padding-left: 1.3rem;
  list-style: decimal;
  overflow-wrap: anywhere;
}
.soft {
  color: var(--color-ink-soft);
  font-size: 0.85rem;
}
</style>
