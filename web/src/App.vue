<script setup lang="ts">
import { computed, onMounted } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { X } from 'lucide-vue-next'
import AppLayout from './components/AppLayout.vue'
import { setUnauthorizedHook } from './api/client'
import {
  appStore,
  dismissToast,
  ensureAccountsLoaded,
  loadPublicAppearance,
  refreshAuthState,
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
    void refreshAuthState().catch(() => {})
    void ensureAccountsLoaded().catch(() => {})
  }
})
</script>

<template>
  <RouterView v-if="isPublicPage" />
  <AppLayout v-else>
    <RouterView />
  </AppLayout>

  <!-- MD3 Snackbar Stack -->
  <div
    class="fixed bottom-20 md:bottom-5 right-4 md:right-5 z-50 flex flex-col gap-2 max-w-sm w-[calc(100vw-2rem)] sm:w-auto pointer-events-none"
  >
    <div
      v-for="t in appStore.toasts"
      :key="t.id"
      class="pointer-events-auto min-h-11 pl-4 pr-2 py-2 rounded-lg shadow-[var(--md-elevation-3)] flex items-center justify-between gap-3 md-body transition-all"
      :class="
        t.kind === 'error'
          ? 'bg-md-error-container text-md-on-error-container'
          : 'bg-md-inverse-surface text-md-inverse-on-surface'
      "
    >
      <span class="leading-snug">{{ t.text }}</span>
      <button
        type="button"
        class="p-1.5 rounded-full opacity-80 hover:opacity-100 cursor-pointer shrink-0"
        title="关闭提示"
        @click="dismissToast(t.id)"
      >
        <X class="w-4 h-4" />
      </button>
    </div>
  </div>
</template>
