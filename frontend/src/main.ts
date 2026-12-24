import { createApp } from 'vue'
import { createPinia } from 'pinia'
import { router } from './router'
import App from './App.vue'
import { vFocusTrap } from './directives/focusTrap'
import './style.css'

createApp(App)
  .use(createPinia())
  .use(router)
  .directive('focus-trap', vFocusTrap)
  .mount('#app')
