import { getCurrentInstance, onUnmounted } from 'vue'
import { ask } from '../services/feedback'
import { getToken } from '../services/token'

export function useUnsavedChanges(dirty: () => boolean) {
  const router = getCurrentInstance()?.appContext.config.globalProperties.$router
  const removeGuard = router?.beforeEach((to, from) => {
    if ((to.path === from.path && to.query.domain === from.query.domain) || to.meta.public || !getToken() || !dirty()) return true
    return ask('Discard your unsaved changes?', 'Discard')
  })
  function beforeUnload(event: BeforeUnloadEvent) {
    if (getToken() && dirty()) event.preventDefault()
  }
  window.addEventListener('beforeunload', beforeUnload)
  onUnmounted(() => {
    removeGuard?.()
    window.removeEventListener('beforeunload', beforeUnload)
  })
}
