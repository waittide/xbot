import { createApp } from 'vue'
import App from './App.vue'
import { router } from './router'
import { hydrateCachedAppearance } from './stores/app'
import './style.css'

hydrateCachedAppearance()
createApp(App).use(router).mount('#app')
