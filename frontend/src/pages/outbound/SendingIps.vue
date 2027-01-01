<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRoute } from 'vue-router'
import { useViewQuery } from '../../composables/useViewQuery'
import PageHeader from '../../components/PageHeader.vue'
import { finished, formatRate } from '../../services/analytics'
import { fetchSendingIps, IP_STATE, sourceId, type SendingIp } from '../../services/sendingIps'

const ips = ref<SendingIp[] | null>(null)
const error = ref('')
const route = useRoute()
const view = useViewQuery()
const address = computed(() => view.get('address'))
const scoped = computed(() => 'vmta_id' in route.query)
const selected = computed(() => sourceId(route.query.vmta_id))
const matches = computed(() => (ips.value ?? []).filter(source =>
  (!scoped.value || source.vmta_id === selected.value) && (!address.value || source.ip === address.value),
))

const lists = (ip: SendingIp): string => {
  if (!ip.lists_asked) return 'Not checked'
  if (!ip.listed_on) return 'Not checked yet'
  if (ip.listed_on.length) return ip.listed_on.map((l) => l.zone).join(', ')
  return ip.unknown_lists?.length ? 'Not known' : 'None'
}
const warmup = (ip: SendingIp): string => {
  const w = ip.warmup
  if (!w || w.status === 'completed') return '—'
  if (w.status === 'draft') return 'Draft'
  return `${w.status === 'paused' ? 'Paused, day' : 'Day'} ${w.stage + 1} of ${w.days}`
}

onMounted(async () => {
  try {
    ips.value = await fetchSendingIps()
  } catch (e: unknown) {
    error.value = e instanceof Error ? e.message : 'Unexpected error'
  }
})
</script>

<template>
  <section>
    <PageHeader
      title="Sending IPs"
      description="How receivers see each address you send from, by the mail of the last 24 hours."
    />
    <RouterLink v-if="address || scoped" to="/outbound/sending-ips">All sending IPs</RouterLink>
    <p v-if="scoped && ips && !matches.length" role="status">The selected VMTA is unavailable.</p>
    <p v-else-if="address && ips && !matches.length" role="status">No current VMTA has this sending IP.</p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="!ips && !error" class="soft">Loading addresses…</p>
    <p v-else-if="ips && !ips.length" class="soft">
      There are no sending addresses. <router-link to="/outbound/vmtas">Add a VMTA</router-link> first.
    </p>
    <div v-else-if="matches.length" class="scroll">
      <table>
        <thead>
          <tr>
            <th scope="col">VMTA</th>
            <th scope="col">State</th>
            <th scope="col" class="num">Messages</th>
            <th scope="col" class="num">Bounced</th>
            <th scope="col">Blocklists</th>
            <th scope="col">Warm-up</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="ip in matches" :key="ip.vmta_id">
            <td>
              <router-link :to="`/outbound/sending-ips/${ip.vmta_id}`" :data-return-focus="'ip-' + ip.vmta_id">{{ ip.name }}</router-link>
              <span class="soft sub">{{ ip.ip }}<template v-if="!ip.enabled">, disabled</template></span>
            </td>
            <td class="state">
              <span :class="['badge', IP_STATE[ip.state][1]]">{{ IP_STATE[ip.state][0] }}</span>
              <span v-for="r in ip.reasons" :key="r" class="soft sub">{{ r }}</span>
            </td>
            <td class="num">{{ finished(ip.day).toLocaleString() }}</td>
            <td class="num">{{ ip.day.bounce_rate === null ? '—' : formatRate(ip.day.bounce_rate) }}</td>
            <td>{{ lists(ip) }}</td>
            <td>{{ warmup(ip) }}</td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>

<style scoped>
.scroll {
  position: relative;
  overflow-x: auto;
}
table {
  width: 100%;
}
.num {
  text-align: right;
  font-variant-numeric: tabular-nums;
}
.state {
  min-width: 12rem;
}
.sub {
  display: block;
}
.soft {
  color: var(--color-ink-soft);
  font-size: 0.85rem;
}
</style>
