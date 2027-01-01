<script setup lang="ts">
import { causeLabel } from '../services/suppressionCauses'

defineProps<{
  entries: readonly {
    at: string
    kind: string
    title: string
    detail?: string | null
    response?: string | null
    cause?: string | null
  }[]
}>()

function time(at: string): string {
  return new Date(at).toLocaleString(undefined, {
    year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric',
    minute: '2-digit', second: '2-digit', fractionalSecondDigits: 3,
  })
}
</script>

<template>
  <ol aria-label="What happened" class="evidence-list">
    <li v-for="(entry, index) in entries" :key="index" :class="'kind-' + entry.kind">
      <strong>{{ entry.title }}</strong>
      <time :datetime="entry.at">{{ time(entry.at) }}</time>
      <p v-if="entry.detail" class="soft">{{ entry.detail }}</p>
      <p v-if="entry.response" class="answer">{{ entry.response }}</p>
      <p v-if="causeLabel(entry.cause)" class="cause">Cause: {{ causeLabel(entry.cause) }}</p>
    </li>
  </ol>
</template>

<style scoped>
.evidence-list { margin: 1rem 0; padding: 0 0 0 1rem; border-left: 2px solid var(--color-line); list-style: none; }
li { position: relative; padding-bottom: 1rem; }
li::before { content: ''; position: absolute; top: .35rem; left: calc(-1rem - 6px); width: 10px; height: 10px; border-radius: 50%; background: var(--color-info); }
li.kind-attempt::before { background: var(--color-warn); }
li.kind-bounce_message::before, li.kind-complaint::before { background: var(--color-danger); }
time, .soft { display: block; color: var(--color-ink-soft); font-size: .8125rem; }
p { margin: .15rem 0 0; overflow-wrap: anywhere; }
.answer { white-space: pre-wrap; }
</style>
