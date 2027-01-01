<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { destinationFor, navigationFor, tabLocation } from '../router/navigation'
import { useAuthStore } from '../stores/auth'

interface Props {
  /** Whether the off-canvas drawer is open (small screens only). */
  open?: boolean
}
withDefaults(defineProps<Props>(), { open: false })
defineEmits<{ (e: 'close'): void }>()

const auth = useAuthStore()
const route = useRoute()

// Single-path/multi-path 24×24 stroke glyphs (currentColor), one per section —
// SVG, not emoji, so they stay crisp and themeable (UX: Style Selection).
const ICONS: Record<string, string[]> = {
  overview: ['M3 3h8v8H3z', 'M13 3h8v8h-8z', 'M13 13h8v8h-8z', 'M3 13h8v8H3z'],
  sending: ['M22 2 11 13', 'M22 2l-7 20-4-9-9-4z'],
  monitoring: ['M22 12h-4l-3 9L9 3l-3 9H2'],
  deliverability: ['M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z', 'M9 12l2 2 4-4'],
  inbound: ['M22 12h-6l-2 3h-4l-2-3H2', 'M5.5 6.5 3 12v6a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-6l-2.5-5.5A2 2 0 0 0 16.7 5H7.3a2 2 0 0 0-1.8 1.5z'],
  operations: ['M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z', 'M19.4 15a1.6 1.6 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.6 1.6 0 0 0-2.7 1.1V21a2 2 0 1 1-4 0v-.1A1.6 1.6 0 0 0 6.6 19l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1A1.6 1.6 0 0 0 3 13.4H3a2 2 0 1 1 0-4h.1A1.6 1.6 0 0 0 4.6 6.8L4.5 6.7a2 2 0 1 1 2.8-2.8l.1.1A1.6 1.6 0 0 0 10 3.1V3a2 2 0 1 1 4 0v.1a1.6 1.6 0 0 0 2.7 1.1l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.6 1.6 0 0 0-.3 1.8V9a1.6 1.6 0 0 0 1.4 1H21a2 2 0 1 1 0 4h-.1a1.6 1.6 0 0 0-1.5 1z'],
  security: ['M19 11H5a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7a2 2 0 0 0-2-2z', 'M7 11V7a5 5 0 0 1 10 0v4'],
  tools: ['M14.7 6.3a4 4 0 0 1-5.4 5.4L4 17v3h3l5.3-5.3a4 4 0 0 1 5.4-5.4l-2.5 2.5-2-2 2.5-2.5z'],
}
function iconPaths(key: string): string[] {
  return ICONS[key] ?? ICONS.overview
}

const filter = ref('')
const groups = computed(() => navigationFor(auth.can, filter.value))
const active = computed(() => destinationFor(route.path, route.query.view)?.label)
const activeGroup = computed(() => navigationFor(auth.can).find(group =>
  group.destinations.some(destination => destination.label === active.value),
)?.label)

// Collapsible accordion state, persisted across sessions. Default: only the
// active section is expanded, keeping the list short (common admin pattern).
const STORAGE_KEY = 'iris.nav.open'
function loadOpen(): Record<string, boolean> {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (raw) {
      const stored = JSON.parse(raw) as Record<string, boolean>
      return activeGroup.value ? { ...stored, [activeGroup.value]: true } : stored
    }
  } catch {
    // ignore malformed storage
  }
  return activeGroup.value ? { [activeGroup.value]: true } : {}
}
const openState = ref<Record<string, boolean>>(loadOpen())

// Keep the active section open on navigation without collapsing the user's
// other manual choices.
watch(activeGroup, (title) => {
  if (title && !openState.value[title]) {
    openState.value = { ...openState.value, [title]: true }
  }
})

function isOpen(title: string): boolean {
  // A search match forces matching groups open so results are always visible.
  if (filter.value.trim()) return true
  return Boolean(openState.value[title])
}

function toggleGroup(title: string): void {
  const next = { ...openState.value, [title]: !openState.value[title] }
  openState.value = next
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next))
  } catch {
    // storage may be unavailable (private mode) — non-fatal
  }
}

function slug(title: string): string {
  return title.toLowerCase().replace(/[^a-z0-9]+/g, '-')
}
</script>

<template>
  <nav v-focus-trap="open ? {onClose: () => $emit('close')} : undefined" class="nav" :class="{ 'is-open': open }" aria-label="Primary">
    <div class="nav-brand">
      <span class="brand-mark">I</span>
      <span class="brand-text">
        <span class="brand-name">Iris</span>
        <span class="brand-sub">KumoMTA Admin</span>
      </span>
      <button type="button" class="btn-ghost nav-close" aria-label="Close menu" @click="$emit('close')">
        ✕
      </button>
    </div>
    <div class="nav-filter">
      <input
        v-model="filter"
        type="search"
        placeholder="Search pages…"
        aria-label="Search navigation"
      />
    </div>
    <div class="nav-scroll">
      <div v-for="group in groups" :key="group.label" class="nav-group">
        <button
          type="button"
          class="nav-section"
          :class="{ 'has-active': activeGroup === group.label }"
          :aria-expanded="isOpen(group.label)"
          :aria-controls="`navsec-${slug(group.label)}`"
          @click="toggleGroup(group.label)"
        >
          <svg class="nav-ico" viewBox="0 0 24 24" aria-hidden="true">
            <path v-for="(d, i) in iconPaths(group.icon)" :key="i" :d="d" />
          </svg>
          <span class="nav-section-title">{{ group.label }}</span>
          <svg class="nav-chevron" :class="{ open: isOpen(group.label) }" viewBox="0 0 24 24" aria-hidden="true">
            <path d="M9 6l6 6-6 6" />
          </svg>
        </button>
        <div v-show="isOpen(group.label)" :id="`navsec-${slug(group.label)}`" class="nav-items">
          <router-link
            v-for="destination in group.destinations"
            :key="destination.label"
            :to="tabLocation(destination.tabs[0])"
            class="nav-link"
            active-class="" exact-active-class=""
            :class="{ 'is-active': destination.label === active }"
          >
            {{ destination.label }}<span v-if="filter.trim() && destination.tabs[0].label !== destination.label"
              class="match-label"> · {{ destination.tabs[0].label }}</span>
          </router-link>
        </div>
      </div>
      <p v-if="groups.length === 0" class="nav-empty">No pages match “{{ filter }}”.</p>
    </div>
  </nav>
</template>

<style scoped>
.match-label { font-size: .75rem; }
.nav {
  width: 16.25rem;
  flex-shrink: 0;
  background: var(--color-surface);
  /* Divider rail between the menu and the content area. */
  border-right: 1px solid var(--color-line);
  box-shadow: 1px 0 0 rgba(0, 0, 0, 0.2);
  display: flex;
  flex-direction: column;
  height: 100vh;
  position: sticky;
  top: 0;
}

/* Brand header — violet mark + product name, inside the drawer (Vuexy). */
.nav-brand {
  display: flex;
  align-items: center;
  gap: 0.6rem;
  padding: 1rem 1rem 0.85rem;
}
.nav-close {
  display: none;
  margin-left: auto;
  width: 2.25rem;
  height: 2.25rem;
  padding: 0 !important;
  font-size: 0.9rem;
}
.brand-mark {
  width: 1.75rem;
  height: 1.75rem;
  display: grid;
  place-items: center;
  border-radius: 0.4rem;
  background: var(--color-brand-600);
  color: #fff;
  font-weight: 700;
  font-size: 0.9rem;
}
.brand-text {
  display: flex;
  flex-direction: column;
  line-height: 1.15;
}
.brand-name {
  font-size: 0.95rem;
  font-weight: 700;
  color: var(--color-ink);
}
.brand-sub {
  font-size: 0.65rem;
  letter-spacing: 0.04em;
  text-transform: uppercase;
  color: var(--color-ink-faint);
}

.nav-filter {
  padding: 0.25rem 0.75rem 0.5rem;
}
.nav-filter input {
  font-size: 0.8125rem;
  padding: 0.4rem 0.6rem;
}
.nav-empty {
  padding: 0.5rem 0.75rem;
  font-size: 0.8125rem;
  color: var(--color-ink-faint);
}
.nav-scroll {
  flex: 1;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: 0.35rem 0.6rem 1rem;
  border-top: 1px solid var(--color-line);
  scrollbar-width: thin;
  scrollbar-color: rgba(225, 222, 245, 0.2) transparent;
}
.nav-scroll::-webkit-scrollbar {
  width: 8px;
}
.nav-scroll::-webkit-scrollbar-thumb {
  background: rgba(225, 222, 245, 0.18);
  border-radius: 4px;
  border: 2px solid transparent;
  background-clip: content-box;
}
.nav-scroll::-webkit-scrollbar-thumb:hover {
  background: rgba(225, 222, 245, 0.3);
  background-clip: content-box;
}

.nav-group {
  margin-bottom: 0.2rem;
}

/* Collapsible section header: icon + title + chevron (accordion). */
.nav-section {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 0.6rem;
  padding: 0.55rem 0.7rem !important;
  margin-bottom: 0.1rem;
  background: transparent !important;
  border: none !important;
  border-radius: 0.5rem;
  color: var(--color-ink-soft) !important;
  font-size: 0.8125rem !important;
  font-weight: 600 !important;
  cursor: pointer;
  transition: background 0.1s ease;
}
.nav-section:hover {
  background: rgba(225, 222, 245, 0.06) !important;
  color: var(--color-ink) !important;
}
.nav-section.has-active {
  color: var(--color-ink) !important;
}
.nav-ico {
  width: 1.1rem;
  height: 1.1rem;
  flex-shrink: 0;
  fill: none;
  stroke: currentColor;
  stroke-width: 2;
  stroke-linecap: round;
  stroke-linejoin: round;
}
.nav-section.has-active .nav-ico {
  stroke: var(--color-brand-300);
}
.nav-section-title {
  flex: 1;
  text-align: left;
  letter-spacing: 0.01em;
}
.nav-chevron {
  width: 1rem;
  height: 1rem;
  flex-shrink: 0;
  fill: none;
  stroke: currentColor;
  stroke-width: 2;
  stroke-linecap: round;
  stroke-linejoin: round;
  opacity: 0.6;
  transition: transform 0.15s ease;
}
.nav-chevron.open {
  transform: rotate(90deg);
}

/* Child links — indented under the section, aligned past the icon. */
.nav-items {
  display: flex;
  flex-direction: column;
  padding: 0.1rem 0 0.35rem 1.7rem;
}
.nav-link {
  display: block;
  padding: 0.4rem 0.75rem;
  margin-bottom: 0.1rem;
  border-radius: 0.5rem;
  font-size: 0.8125rem;
  font-weight: 500;
  color: var(--color-ink-soft);
  text-decoration: none;
  transition:
    background 0.1s ease,
    color 0.1s ease;
}
.nav-link:hover {
  background: rgba(225, 222, 245, 0.06);
  color: var(--color-ink);
  text-decoration: none;
}
.nav-link.is-active {
  background: var(--color-brand-50);
  color: var(--color-brand-300);
  font-weight: 600;
}

/* Off-canvas drawer on small screens: fixed, slides in from the left. */
@media (max-width: 900px) {
  .nav {
    position: fixed;
    top: 0;
    left: 0;
    z-index: 50;
    height: 100vh;
    width: 17rem;
    max-width: 85vw;
    transform: translateX(-100%);
    transition: transform 0.2s ease;
    box-shadow: 2px 0 24px rgba(0, 0, 0, 0.4);
  }
  .nav.is-open {
    transform: translateX(0);
  }
  .nav-close {
    display: grid;
    place-items: center;
  }
}
</style>
