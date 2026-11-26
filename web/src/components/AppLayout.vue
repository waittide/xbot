<script setup lang="ts">
import { computed, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import {
  AlertTriangle,
  Bot,
  LayoutDashboard,
  LogOut,
  Menu,
  Moon,
  Network,
  PanelLeftClose,
  Settings,
  Sun,
  TerminalSquare,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import { appStore, pushToast, saveAppearance, setAuthSession } from '../stores/app'

const route = useRoute()
const router = useRouter()

const scrolled = ref(false)

const isDrawerExpanded = computed(() => appStore.appearance.sidebarPinned)

const navItems = [
  { to: '/', name: 'overview', label: '总览', icon: LayoutDashboard },
  { to: '/accounts', name: 'accounts', label: '实例', icon: Bot },
  { to: '/config', name: 'config', label: '网关', icon: Network },
  { to: '/debug', name: 'debug', label: '调试', icon: TerminalSquare },
  { to: '/settings', name: 'settings', label: '设置', icon: Settings },
]

const onlineCount = computed(
  () => appStore.accounts.filter((a) => a.status === 'online').length,
)

function isActive(path: string): boolean {
  return route.path === path
}

function onMainScroll(ev: Event) {
  const el = ev.target as HTMLElement
  scrolled.value = el.scrollTop > 8
}

function toggleDark() {
  const next = appStore.isDark ? 'light' : 'dark'
  void saveAppearance({ mode: next })
}

function toggleDrawer() {
  void saveAppearance({ sidebarPinned: !appStore.appearance.sidebarPinned })
}

async function handleLogout() {
  try {
    await apiFetch('/api/logout', { method: 'POST' })
  } catch {
    // ignore
  }
  setAuthSession('')
  pushToast('已退出登录', 'info')
  await router.push('/login')
}
</script>

<template>
  <div class="h-dvh flex flex-col md:flex-row bg-md-surface-container text-md-on-surface overflow-hidden">
    <!-- Desktop MD3 Navigation Rail (76px) / Standard Navigation Drawer (216px) -->
    <aside
      class="hidden md:flex flex-col shrink-0 select-none transition-[width] duration-200 ease-[cubic-bezier(0.2,0,0,1)] py-3"
      :class="isDrawerExpanded ? 'w-54 px-3' : 'w-19 items-center px-2'"
    >
      <div
        class="flex items-center h-12 mb-3"
        :class="isDrawerExpanded ? 'justify-between px-2 w-full' : 'justify-center'"
      >
        <div v-if="isDrawerExpanded" class="flex items-center gap-2.5 min-w-0">
          <div
            class="w-8 h-8 rounded-xl bg-md-primary text-md-on-primary flex items-center justify-center shrink-0"
          >
            <Bot class="w-4.5 h-4.5" />
          </div>
          <span class="md-title truncate">XBot</span>
        </div>

        <button
          type="button"
          class="md-icon-btn"
          :title="isDrawerExpanded ? '收起导航栏' : '展开导航栏'"
          @click="toggleDrawer"
        >
          <PanelLeftClose v-if="isDrawerExpanded" class="w-5 h-5" />
          <Menu v-else class="w-5 h-5" />
        </button>
      </div>

      <nav class="flex-1 flex flex-col gap-1 w-full overflow-y-auto">
        <RouterLink
          v-for="item in navItems"
          :key="item.to"
          :to="item.to"
          :class="
            isDrawerExpanded
              ? [
                  'h-11 px-3.5 rounded-full flex items-center gap-3 md-label transition-colors',
                  isActive(item.to)
                    ? 'bg-md-secondary-container text-md-on-secondary-container'
                    : 'text-md-on-surface-variant hover:bg-md-on-surface/8 hover:text-md-on-surface',
                ]
              : 'group flex flex-col items-center gap-1 py-1.5 text-center'
          "
        >
          <template v-if="isDrawerExpanded">
            <component :is="item.icon" class="w-5 h-5 shrink-0" />
            <span class="truncate flex-1 text-left">{{ item.label }}</span>
            <span
              v-if="item.name === 'accounts' && onlineCount > 0"
              class="md-badge md-badge-tonal tabular-nums"
            >
              {{ onlineCount }}
            </span>
          </template>

          <template v-else>
            <div
              class="relative w-14 h-8 rounded-full flex items-center justify-center transition-colors"
              :class="
                isActive(item.to)
                  ? 'bg-md-secondary-container text-md-on-secondary-container'
                  : 'text-md-on-surface-variant group-hover:bg-md-on-surface/8 group-hover:text-md-on-surface'
              "
            >
              <component :is="item.icon" class="w-5 h-5" />
              <span
                v-if="item.name === 'accounts' && onlineCount > 0"
                class="absolute -top-1 right-1 min-w-4 h-4 px-1 rounded-full bg-md-primary text-md-on-primary text-[10px] font-semibold flex items-center justify-center tabular-nums"
              >
                {{ onlineCount }}
              </span>
            </div>
            <span
              class="text-xs transition-colors"
              :class="
                isActive(item.to)
                  ? 'text-md-on-surface font-medium'
                  : 'text-md-on-surface-variant'
              "
            >
              {{ item.label }}
            </span>
          </template>
        </RouterLink>
      </nav>
    </aside>

    <!-- Main MD3 Tonal Surface Sheet (Borderless) -->
    <div
      class="flex-1 flex flex-col min-w-0 bg-md-surface md:my-2 md:mr-2 md:rounded-[24px] overflow-hidden"
    >
      <header
        class="h-14 shrink-0 px-4 md:px-6 flex items-center justify-between transition-colors duration-150"
        :class="scrolled ? 'bg-md-surface-container-low' : 'bg-md-surface'"
      >
        <h1 class="md-title-lg truncate">
          {{ (route.meta.title as string) || 'XBot' }}
        </h1>

        <div class="flex items-center gap-1.5">
          <RouterLink
            v-if="appStore.mustChangePassword"
            to="/settings"
            class="md-badge md-badge-warn"
          >
            <AlertTriangle class="w-3.5 h-3.5" />
            <span>修改初始密码</span>
          </RouterLink>

          <!-- Calm UI: only surface status indicator when degraded/disconnected -->
          <span
            v-if="appStore.sseStatus !== 'connected'"
            class="md-badge"
            :class="
              appStore.sseStatus === 'reconnecting' ? 'md-badge-warn' : 'md-badge-error'
            "
          >
            {{ appStore.sseStatus === 'reconnecting' ? '同步重连中' : '同步已断开' }}
          </span>

          <button
            type="button"
            class="md-icon-btn"
            title="切换深浅色"
            @click="toggleDark"
          >
            <Sun v-if="appStore.isDark" class="w-5 h-5" />
            <Moon v-else class="w-5 h-5" />
          </button>

          <button
            type="button"
            class="md-icon-btn hover:text-md-error"
            title="退出登录"
            @click="handleLogout"
          >
            <LogOut class="w-5 h-5" />
          </button>
        </div>
      </header>

      <main
        class="flex-1 overflow-y-auto px-4 md:px-6 pb-6 pt-1"
        @scroll.passive="onMainScroll"
      >
        <div class="max-w-6xl mx-auto">
          <slot />
        </div>
      </main>
    </div>

    <!-- Mobile MD3 Bottom Navigation Bar (5 Destinations) -->
    <nav
      class="md:hidden h-16 shrink-0 bg-md-surface-container grid grid-cols-5 items-center px-1 select-none"
    >
      <RouterLink
        v-for="item in navItems"
        :key="item.to"
        :to="item.to"
        class="flex flex-col items-center justify-center gap-0.5 py-1"
      >
        <div
          class="w-14 h-7 rounded-full flex items-center justify-center transition-colors"
          :class="
            isActive(item.to)
              ? 'bg-md-secondary-container text-md-on-secondary-container'
              : 'text-md-on-surface-variant'
          "
        >
          <component :is="item.icon" class="w-4.5 h-4.5" />
        </div>
        <span
          class="text-[11px] truncate max-w-full"
          :class="
            isActive(item.to)
              ? 'text-md-on-surface font-medium'
              : 'text-md-on-surface-variant'
          "
        >
          {{ item.label }}
        </span>
      </RouterLink>
    </nav>
  </div>
</template>
