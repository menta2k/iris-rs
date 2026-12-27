<script setup lang="ts">
interface Props {
  title: string
  description?: string
}
defineProps<Props>()
</script>

<template>
  <header class="page-header">
    <div class="page-header-text">
      <h2 class="page-header-title">{{ title }}</h2>
      <p v-if="description" class="page-header-desc">{{ description }}</p>
    </div>
    <div class="page-header-actions">
      <slot name="actions" />
    </div>
  </header>
</template>

<style scoped>
.page-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 1rem;
  margin-bottom: 1.5rem;
}
.page-header :deep(h2) {
  margin: 0;
  line-height: 1.2;
}
.page-header-desc {
  margin: 0.4rem 0 0;
  color: var(--color-ink-soft);
  font-size: 0.875rem;
  max-width: 68ch;
}
.page-header-actions {
  display: flex;
  gap: 0.5rem;
  flex-shrink: 0;
  padding-top: 0.15rem;
}
@media (max-width: 640px) {
  .page-header,
  .page-header-actions {
    flex-wrap: wrap;
  }
}
</style>
