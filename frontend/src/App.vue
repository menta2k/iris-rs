<script setup lang="ts">
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import NavSidebar from './components/NavSidebar.vue'
import { useAuthStore } from './stores/auth'

const auth = useAuthStore()
const route = useRoute()

// Chrome (nav) only once authenticated and off the login page.
const showChrome = computed(() => auth.isAuthenticated && route.path !== '/login')
</script>

<template>
  <div class="app-shell">
    <div class="layout">
      <NavSidebar v-if="showChrome" />
      <div class="main-col">
        <header v-if="showChrome" class="appbar">
          <div v-if="auth.user" class="whoami">
            <span class="whoami-email">{{ auth.user.email }}</span>
            <span class="whoami-role">{{ auth.user.roles.join(', ') }}</span>
          </div>
          <button type="button" class="btn-ghost signout" @click="auth.logout()">
            Sign out
          </button>
        </header>
        <main class="content" :class="{ 'content-plain': !showChrome }">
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
  justify-content: flex-end;
  gap: 1rem;
  padding: 0 1.5rem;
  background: var(--color-chrome);
  border-bottom: 1px solid var(--color-chrome-line);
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

@media (max-width: 640px) {
  .content {
    padding: 1.25rem 1rem;
  }
}
</style>
