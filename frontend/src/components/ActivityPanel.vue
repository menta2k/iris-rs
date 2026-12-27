<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { apiFetch } from '../services/http'
import { type TimelinePoint, finished, formatRate } from '../services/analytics'
import { useAuthStore } from '../stores/auth'
import { useLatestRequest } from '../composables/useLatestRequest'

const props = defineProps<{hours:number; partial:boolean}>()
const auth = useAuthStore()
const requests = useLatestRequest()
const data = ref<TimelinePoint[]>([])
const end = ref(0)
const error = ref('')
const loading = ref(false)
const hour = 3600000
watch(()=>props.hours,async hours=>{
  const turn = requests.begin()
  loading.value=true
  error.value=''
  try {
    const reply = await apiFetch<{data:TimelinePoint[];end:string}>('/dashboard/activity?hours='+hours,{signal:turn.signal})
    if (!turn.current()) return
    data.value=reply.data
    end.value=Date.parse(reply.end)
  } catch {
    if (turn.current()) error.value='Recent activity is unavailable. Try refreshing.'
  } finally {
    if (turn.current()) loading.value=false
  }
},{immediate:true})

const buckets = computed(()=>{
  const byTime = new Map(data.value.map(p=>[Date.parse(p.at),p]))
  const step = props.hours>24 ? 24:1
  const result = []
  for (let i=2*props.hours;i>0;i-=step) {
    const at=end.value-i*hour
    const row={at,delivered:0,bounced:0,expired:0,deferred:0,complained:0}
    for (let j=0;j<step;j++) {
      const p=byTime.get(at+j*hour)
      if (!p) continue
      row.delivered+=p.delivered
      row.bounced+=p.bounced
      row.expired+=p.expired
      row.deferred+=p.deferred
    }
    result.push(row)
  }
  return result
})
const current = computed(()=>buckets.value.slice(buckets.value.length/2))
const previous = computed(()=>buckets.value.slice(0,buckets.value.length/2))
type Bucket = typeof current.value[number]
const total = (list:Bucket[], field:(r:Bucket)=>number) => list.reduce((n,r)=>n+field(r),0)
const metrics = computed(()=>{
  const count = (rows:Bucket[])=>total(rows,finished)
  const delivered = (rows:Bucket[])=>total(rows,r=>r.delivered)
  const bounced = (rows:Bucket[])=>total(rows,r=>r.bounced)
  const rate = (rows:Bucket[])=>count(rows) ? delivered(rows)/count(rows) : null
  return [
    {label:'Finished messages', read:count, kind:'', color:'brand-300'},
    {label:'Delivery rate', read:rate, kind:'Delivery', color:'success'},
    {label:'Bounces', read:bounced, kind:'Bounce', color:'danger'},
    {label:'Expired', read:(rows:Bucket[])=>total(rows,r=>r.expired),kind:'Expiration',color:'warn'},
  ].map(m=>{
    const n=m.read(current.value), prior=m.read(previous.value)
    const delta=n===null || prior===null || props.partial ? null : n-prior
    const points=current.value.map(row=>m.read([row]) ?? 0)
    const max=Math.max(1,...points)
    return {...m, value:n===null?'—':m.read===rate?formatRate(n,2):n.toLocaleString(),
      change:delta===null?'No comparison':(delta>0?'+':'')+(m.read===rate?(100*delta).toFixed(2)+' pp':delta.toLocaleString()),
      spark:points.map((y,i)=>[100*i/Math.max(1,points.length-1),27-24*y/max].join(',')).join(' ')}
  })
})
const peak = computed(()=>Math.max(1,...current.value.map(p=>finished(p)+p.deferred)))
const empty = computed(()=>current.value.every(p=>!finished(p) && !p.deferred))
function time(ms:number) {
  return new Date(ms).toLocaleString(undefined,{month:'short',day:'numeric',hour:'2-digit',minute:'2-digit'})
}
</script>

<template>
  <p v-if="error" role="alert" class="error">{{error}}</p>
  <p v-else-if="loading" role="status">Loading activity…</p>
  <template v-else>
    <div class="metrics">
      <component :is="auth.can('mail:read')?'router-link':'div'" v-for="m in metrics" :key="m.label"
        :to="{path:'/operations/mail-logs',query:{hours:String(hours),kind:m.kind||undefined}}" class="card metric"
        :style="{'--accent':'var(--color-'+m.color+')'}">
        <span>{{m.label}}</span><strong>{{m.value}}</strong>
        <div><small>{{m.change}}</small>
          <svg v-if="current.length>1 && !empty" viewBox="0 0 100 30" aria-hidden="true">
            <polyline :points="m.spark" stroke="currentColor" fill="none" stroke-width="2.5" stroke-linejoin="round"/>
          </svg>
        </div>
      </component>
    </div>
    <div class="activity card">
      <header><h3>Delivery activity</h3><span>{{hours>24?'Daily':'Hourly'}} · {{time(end-hours*hour)}} – now</span></header>
      <p v-if="empty">No mail activity in this range. Choose a longer range or check that workers are processing events.</p>
      <template v-else>
        <div class="legend">
          <span class="sent">Delivered</span><span class="failed">Bounced or expired</span><span class="waiting">Deferred attempts</span>
        </div>
        <div class="bars">
          <div v-for="p in current" :key="p.at" class="bar" tabindex="0"
            :aria-label="time(p.at)+' · '+p.delivered+' delivered, '+(p.bounced+p.expired)+' failed, '+p.deferred+' deferred'">
            <i class="sent" :style="{height:100*p.delivered/peak+'%'}"></i>
            <i class="failed" :style="{height:100*(p.bounced+p.expired)/peak+'%'}"></i>
            <i class="waiting" :style="{height:100*p.deferred/peak+'%'}"></i>
          </div>
        </div>
        <div class="axis"><span>{{time(end-hours*hour)}}</span><span>Peak {{peak.toLocaleString()}}</span><span>Now</span></div>
      </template>
      <small>Changes compare the preceding period. The current hour is incomplete. Rates use percentage points (pp).</small>
    </div>
  </template>
</template>

<style scoped>
.metrics {display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:1rem;margin-bottom:1rem}
.metric {display:grid;gap:.45rem;color:var(--color-ink-soft);font-size:.875rem;min-width:0}
a.metric:hover {border-color:var(--accent);text-decoration:none}
.metric strong {font-variant-numeric:tabular-nums;color:var(--color-ink);font-size:clamp(1.35rem,2.1vw,2rem);letter-spacing:-.03em;overflow-wrap:anywhere}
.metric div,header,.axis,.legend {display:flex;justify-content:space-between;align-items:center;gap:.5rem;flex-wrap:wrap}
.metric svg {width:42%;max-height:2rem;color:var(--accent)}
small,.axis,header span,.legend {color:var(--color-ink-soft);font-size:.8125rem}
.activity {margin-bottom:1rem}
h3 {margin:0}
.legend {justify-content:start;gap:1rem;margin:1rem 0}
.legend span::before {content:'';display:inline-block;width:.55rem;height:.55rem;border-radius:50%;background:var(--series);margin-right:.4rem}
.sent {--series:var(--color-success)}
.failed {--series:var(--color-danger)}
.waiting {--series:var(--color-warn)}
.bars {display:flex;gap:1%;height:10rem;position:relative;background:repeating-linear-gradient(to top,var(--color-line) 0 1px, transparent 1px 25%)}
.bar {flex:1;display:flex;flex-direction:column-reverse;align-items:center}
.bar i {width:100%;max-width:5rem;background:var(--series);border-radius:3px}
.bar:is(:hover,:focus)::after {content:attr(aria-label);position:absolute;top:0;left:0;padding:.6rem;background:var(--color-canvas);border:1px solid var(--color-line);border-radius:.5rem;font-size:.875rem;pointer-events:none}
.axis {margin:.5rem 0}
@media(max-width:1100px){.metrics{grid-template-columns:repeat(2,minmax(0,1fr));gap:.65rem}.metric{padding:.85rem}}
</style>
