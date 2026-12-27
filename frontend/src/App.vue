<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import AlertBadge from './components/AlertBadge.vue'
import NavSidebar from './components/NavSidebar.vue'
import { useAuthStore } from './stores/auth'

const auth = useAuthStore()
const route = useRoute()

// Chrome (nav) only once authenticated and off the login page.
const showChrome = computed(() => auth.isAuthenticated && route.path !== '/login')

// Off-canvas nav on small screens: toggled by the appbar hamburger, closed on
// navigation, backdrop tap, or Escape.
const navOpen = ref(false)
watch(
  () => route.fullPath,
  () => {
    navOpen.value = false
  },
)

function onKey(e: KeyboardEvent): void {
  if (e.key === 'Escape') navOpen.value = false
}
onMounted(() => window.addEventListener('keydown', onKey))
onUnmounted(() => window.removeEventListener('keydown', onKey))
</script>

<template>
  <div class="app-shell">
    <a v-if="showChrome" href="#main-content" class="skip-link">Skip to main content</a>
    <div class="layout">
      <NavSidebar v-if="showChrome" :open="navOpen" @close="navOpen = false" />
      <div
        v-if="showChrome && navOpen"
        class="nav-backdrop"
        aria-hidden="true"
        @click="navOpen = false"
      ></div>
      <div class="main-col">
        <header v-if="showChrome" class="appbar">
          <button
            type="button"
            class="btn-ghost nav-toggle"
            :aria-expanded="navOpen"
            aria-label="Toggle navigation menu"
            @click="navOpen = !navOpen"
          >
            <span class="burger" aria-hidden="true"></span>
          </button>
          <div class="appbar-spacer"></div>
          <AlertBadge v-if="auth.can('alerts:read')" />
          <div v-if="auth.user" class="whoami">
            <span class="whoami-email">{{ auth.user.email }}</span>
            <span class="whoami-role">{{ auth.user.roles.join(', ') }}</span>
          </div>
          <button type="button" class="btn-ghost signout" @click="auth.logout()">
            Sign out
          </button>
        </header>
        <main id="main-content" class="content" :class="{ 'content-plain': !showChrome }">
          <router-view />
        </main>
      </div>
    </div>
  </div>
</template>

<style scoped>
.app-shell {
  min-height: 100vh;
}

/* Skip link — hidden until focused, then pinned top-left above the chrome. */
.skip-link {
  position: fixed;
  top: 0.5rem;
  left: 0.5rem;
  z-index: 100;
  transform: translateY(-150%);
  padding: 0.5rem 0.9rem;
  background: var(--color-brand-600);
  color: #fff;
  border-radius: 0.4rem;
  text-decoration: none;
  transition: transform 0.15s ease;
}
.skip-link:focus {
  transform: translateY(0);
}

.layout {
  display: flex;
  align-items: stretch;
  min-height: 100vh;
}

.main-col {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
}

/* Slim app bar — user + sign-out on the right, Vuexy-style. */
.appbar {
  position: sticky;
  top: 0;
  z-index: 20;
  height: 3.5rem;
  display: flex;
  align-items: center;
  gap: 1rem;
  padding: 0 1.5rem;
  background: var(--color-chrome);
  border-bottom: 1px solid var(--color-chrome-line);
}
.appbar-spacer {
  flex: 1;
}

/* Hamburger — only shown when the sidebar is off-canvas (≤900px). */
.nav-toggle {
  display: none;
  width: 2.5rem;
  height: 2.5rem;
  padding: 0 !important;
  place-items: center;
}
.burger,
.burger::before,
.burger::after {
  display: block;
  width: 1.1rem;
  height: 2px;
  background: var(--color-chrome-bright);
  border-radius: 2px;
  position: relative;
}
.burger::before,
.burger::after {
  content: '';
  position: absolute;
  left: 0;
}
.burger::before {
  top: -0.35rem;
}
.burger::after {
  top: 0.35rem;
}

/* Dimmed backdrop behind the off-canvas drawer. */
.nav-backdrop {
  position: fixed;
  inset: 0;
  z-index: 40;
  background: rgba(0, 0, 0, 0.5);
}
.whoami {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  line-height: 1.25;
}
.whoami-email {
  font-size: 0.8125rem;
  font-weight: 600;
  color: var(--color-ink);
}
.whoami-role {
  font-size: 0.7rem;
  color: var(--color-chrome-soft);
  text-transform: capitalize;
}
.signout {
  padding: 0.35rem 0.85rem !important;
  font-size: 0.8125rem !important;
}

.content {
  flex: 1;
  min-width: 0;
  padding: 1.75rem 2rem;
  max-width: 1280px;
}
.content-plain {
  max-width: none;
  display: flex;
  justify-content: center;
}

/* Below 900px the sidebar goes off-canvas; the hamburger controls it. */
@media (max-width: 900px) {
  .nav-toggle {
    display: grid;
  }
}

@media (max-width: 640px) {
  .content {
    padding: 1.25rem 1rem;
  }
  .whoami {
    display: none;
  }
}
</style>
