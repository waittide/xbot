<script setup lang="ts">
import { computed, onMounted } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import AppLayout from './components/AppLayout.vue'
import { setUnauthorizedHook } from './api/client'
import {
  appStore,
  loadPublicAppearance,
  refreshAccountsAndConnections,
  setAuthSession,
  startRealtimeStateStream,
} from './stores/app'

const route = useRoute()
const router = useRouter()

const isPublicPage = computed(() => Boolean(route.meta.public))

onMounted(async () => {
  setUnauthorizedHook(() => {
    setAuthSession('')
    void router.push('/login')
  })

  await loadPublicAppearance()
  if (appStore.token) {
    startRealtimeStateStream()
    void refreshAccountsAndConnections()
  }
})
</script>

<template>
  <RouterView v-if="isPublicPage" />
  <AppLayout v-else>
    <RouterView />
  </AppLayout>

  <!-- Global Toast Stack -->
  <div class="fixed bottom-5 right-5 z-50 flex flex-col gap-2 pointer-events-none">
    <div
      v-for="t in appStore.toasts"
      :key="t.id"
      class="pointer-events-auto px-4 py-2.5 rounded-xl shadow-lg border backdrop-blur-xl text-sm font-medium transition-all"
      :class="{
        'bg-emerald-500/15 border-emerald-500/30 text-emerald-700 dark:text-emerald-300':
          t.kind === 'success',
        'bg-rose-500/15 border-rose-500/30 text-rose-700 dark:text-rose-300':
          t.kind === 'error',
        'bg-card/90 border-border text-foreground': t.kind === 'info',
      }"
    >
      {{ t.text }}
    </div>
  </div>
</template>
