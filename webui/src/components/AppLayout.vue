<script setup lang="ts">
import { computed, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import {
  LayoutDashboard,
  Users,
  Network,
  ScrollText,
  TerminalSquare,
  Settings,
  Sun,
  Moon,
  LogOut,
  Menu,
  PanelLeftClose,
  Plus,
  X,
  Bot,
  AlertTriangle,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import { appStore, pushToast, saveAppearance, setAuthSession } from '../stores/app'

const route = useRoute()
const router = useRouter()

const mobileDrawerOpen = ref(false)
const scrolled = ref(false)

const isDrawerExpanded = computed(() => appStore.appearance.sidebarPinned)

const navItems = [
  { to: '/', name: 'overview', label: '总览', shortLabel: '总览', icon: LayoutDashboard },
  { to: '/accounts', name: 'accounts', label: '账号实例', shortLabel: '账号', icon: Users },
  { to: '/config', name: 'config', label: '节点配置', shortLabel: '配置', icon: Network },
  { to: '/logs', name: 'logs', label: '实时日志', shortLabel: '日志', icon: ScrollText },
  { to: '/debug', name: 'debug', label: '调试控制台', shortLabel: '调试', icon: TerminalSquare },
  { to: '/settings', name: 'settings', label: '系统设置', shortLabel: '设置', icon: Settings },
]

const onlineCount = computed(
  () => appStore.accounts.filter((a) => a.status === 'online').length,
)

function onMainScroll(ev: Event) {
  const el = ev.target as HTMLElement
  scrolled.value = el.scrollTop > 8
}

function toggleDark() {
  const next = appStore.appearance.mode === 'dark' ? 'light' : 'dark'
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
  pushToast('已安全退出登录', 'info')
  await router.push('/login')
}
</script>

<template>
  <div class="h-dvh flex flex-col md:flex-row bg-md-surface-container text-md-on-surface overflow-hidden">
    <!-- Desktop MD3 Navigation Rail (80px) or Standard Navigation Drawer (264px) -->
    <aside
      class="hidden md:flex flex-col shrink-0 select-none transition-[width] duration-250 ease-[cubic-bezier(0.2,0,0,1)] py-3"
      :class="isDrawerExpanded ? 'w-66 px-3' : 'w-20 items-center px-2'"
    >
      <!-- Rail / Drawer Header -->
      <div
        class="flex items-center h-14 mb-2"
        :class="isDrawerExpanded ? 'justify-between px-2 w-full' : 'justify-center'"
      >
        <div v-if="isDrawerExpanded" class="flex items-center gap-3 min-w-0">
          <div
            class="w-9 h-9 rounded-xl bg-md-primary text-md-on-primary flex items-center justify-center shrink-0"
          >
            <Bot class="w-5 h-5" />
          </div>
          <div class="truncate">
            <div class="md-title-medium truncate">SnowLagrange</div>
            <div class="md-label-small text-md-on-surface-variant">OneBot v11 · MD3</div>
          </div>
        </div>

        <button
          type="button"
          class="md-icon-btn"
          :title="isDrawerExpanded ? '收起为导航栏 (Navigation Rail)' : '展开导航抽屉 (Navigation Drawer)'"
          @click="toggleDrawer"
        >
          <PanelLeftClose v-if="isDrawerExpanded" class="w-5 h-5" />
          <Menu v-else class="w-5 h-5" />
        </button>
      </div>

      <!-- MD3 Primary FAB / Extended FAB -->
      <div class="mb-4" :class="isDrawerExpanded ? 'px-1 w-full' : ''">
        <button
          type="button"
          class="md-fab"
          :class="isDrawerExpanded ? 'w-full px-5 justify-start' : 'w-14'"
          title="接入或新建机器人实例"
          @click="router.push('/accounts')"
        >
          <Plus class="w-5 h-5 shrink-0" />
          <span v-if="isDrawerExpanded" class="truncate">接入机器人</span>
        </button>
      </div>

      <!-- MD3 Navigation Destinations -->
      <nav class="flex-1 flex flex-col gap-1.5 w-full overflow-y-auto">
        <RouterLink
          v-for="item in navItems"
          :key="item.to"
          :to="item.to"
          :class="
            isDrawerExpanded
              ? [
                  'h-13 px-4 rounded-full flex items-center gap-3 md-label-large transition-colors',
                  route.path === item.to
                    ? 'bg-md-secondary-container text-md-on-secondary-container'
                    : 'text-md-on-surface-variant hover:bg-md-on-surface/8 hover:text-md-on-surface',
                ]
              : 'group flex flex-col items-center gap-1 py-1 text-center'
          "
        >
          <!-- Expanded Drawer Item -->
          <template v-if="isDrawerExpanded">
            <component :is="item.icon" class="w-5 h-5 shrink-0" />
            <span class="truncate flex-1">{{ item.label }}</span>
            <span
              v-if="item.name === 'accounts' && onlineCount > 0"
              class="px-2 py-0.5 rounded-full md-label-small tabular-nums bg-md-primary text-md-on-primary"
            >
              {{ onlineCount }}
            </span>
          </template>

          <!-- Compact MD3 Rail Item (56x32px Active Pill Indicator) -->
          <template v-else>
            <div
              class="relative w-14 h-8 rounded-full flex items-center justify-center transition-colors"
              :class="
                route.path === item.to
                  ? 'bg-md-secondary-container text-md-on-secondary-container'
                  : 'text-md-on-surface-variant group-hover:bg-md-on-surface/8 group-hover:text-md-on-surface'
              "
            >
              <component :is="item.icon" class="w-5 h-5" />
              <span
                v-if="item.name === 'accounts' && onlineCount > 0"
                class="absolute -top-1 right-1.5 min-w-4 h-4 px-1 rounded-full bg-md-primary text-md-on-primary text-[10px] font-bold flex items-center justify-center tabular-nums"
              >
                {{ onlineCount }}
              </span>
            </div>
            <span
              class="md-label-medium transition-colors"
              :class="
                route.path === item.to
                  ? 'text-md-on-surface font-semibold'
                  : 'text-md-on-surface-variant'
              "
            >
              {{ item.shortLabel }}
            </span>
          </template>
        </RouterLink>
      </nav>

      <!-- Drawer Footer -->
      <div
        v-if="isDrawerExpanded"
        class="mt-2 pt-3 px-4 border-t border-md-outline-variant/60 flex items-center justify-between md-body-small text-md-on-surface-variant"
      >
        <span>Rust Edition 2024</span>
        <span class="font-mono tabular-nums">v0.1.0</span>
      </div>
    </aside>

    <!-- Mobile Modal Navigation Drawer -->
    <div
      v-if="mobileDrawerOpen"
      class="fixed inset-0 z-40 bg-black/42 flex md:hidden"
      @click="mobileDrawerOpen = false"
    >
      <aside
        class="w-72 h-full bg-md-surface-container-low rounded-r-[28px] p-4 flex flex-col gap-2 shadow-[var(--md-elevation-3)]"
        @click.stop
      >
        <div class="flex items-center justify-between px-2 h-12 mb-1">
          <div class="flex items-center gap-2.5">
            <div class="w-8 h-8 rounded-xl bg-md-primary text-md-on-primary flex items-center justify-center">
              <Bot class="w-4.5 h-4.5" />
            </div>
            <span class="md-title-medium">SnowLagrange</span>
          </div>
          <button type="button" class="md-icon-btn" @click="mobileDrawerOpen = false">
            <X class="w-5 h-5" />
          </button>
        </div>

        <RouterLink
          v-for="item in navItems"
          :key="item.to"
          :to="item.to"
          class="h-13 px-4 rounded-full flex items-center gap-3 md-label-large"
          :class="
            route.path === item.to
              ? 'bg-md-secondary-container text-md-on-secondary-container'
              : 'text-md-on-surface-variant hover:bg-md-on-surface/8'
          "
          @click="mobileDrawerOpen = false"
        >
          <component :is="item.icon" class="w-5 h-5" />
          <span>{{ item.label }}</span>
        </RouterLink>
      </aside>
    </div>

    <!-- Main MD3 Surface Sheet -->
    <div
      class="flex-1 flex flex-col min-w-0 bg-md-surface md:my-2 md:mr-2 md:rounded-[28px] overflow-hidden border border-md-outline-variant/40"
    >
      <!-- MD3 Small/Medium Top App Bar -->
      <header
        class="h-16 shrink-0 px-4 md:px-6 flex items-center justify-between transition-colors duration-200"
        :class="
          scrolled
            ? 'bg-md-surface-container border-b border-md-outline-variant/50'
            : 'bg-md-surface'
        "
      >
        <div class="flex items-center gap-3 min-w-0">
          <button
            type="button"
            class="md:hidden md-icon-btn"
            title="打开菜单"
            @click="mobileDrawerOpen = true"
          >
            <Menu class="w-5 h-5" />
          </button>
          <div class="truncate">
            <h1 class="md-title-large truncate">
              {{ (route.meta.title as string) || '管理控制台' }}
            </h1>
            <p class="md-body-small text-md-on-surface-variant truncate hidden sm:block">
              {{ (route.meta.subtitle as string) || '' }}
            </p>
          </div>
        </div>

        <div class="flex items-center gap-2">
          <!-- Initial Password Security Assist Chip -->
          <RouterLink
            v-if="appStore.mustChangePassword"
            to="/settings"
            class="hidden sm:inline-flex items-center gap-1.5 h-8 px-3 rounded-lg md-label-medium bg-md-tertiary-container text-md-on-tertiary-container"
          >
            <AlertTriangle class="w-3.5 h-3.5" />
            <span>请修改初始密码</span>
          </RouterLink>

          <!-- Live SSE Status Chip -->
          <div
            class="inline-flex items-center gap-2 h-8 px-3 rounded-lg border border-md-outline-variant bg-md-surface-container-low md-label-medium"
          >
            <span
              class="w-2 h-2 rounded-full"
              :class="{
                'bg-emerald-500 animate-pulse': appStore.sseStatus === 'connected',
                'bg-amber-500 animate-pulse': appStore.sseStatus === 'reconnecting',
                'bg-rose-500': appStore.sseStatus === 'disconnected',
              }"
            />
            <span class="text-md-on-surface-variant">
              {{
                appStore.sseStatus === 'connected'
                  ? '实时同步'
                  : appStore.sseStatus === 'reconnecting'
                    ? '重连中'
                    : '离线'
              }}
            </span>
          </div>

          <button
            type="button"
            class="md-icon-btn"
            title="切换浅色 / 深色模式"
            @click="toggleDark"
          >
            <Moon v-if="appStore.appearance.mode !== 'dark'" class="w-5 h-5" />
            <Sun v-else class="w-5 h-5" />
          </button>

          <button
            type="button"
            class="md-icon-btn hover:!text-md-error"
            title="退出登录"
            @click="handleLogout"
          >
            <LogOut class="w-5 h-5" />
          </button>
        </div>
      </header>

      <!-- Scrollable Viewport -->
      <main
        class="flex-1 overflow-y-auto px-4 md:px-6 pb-6 pt-2"
        @scroll.passive="onMainScroll"
      >
        <slot />
      </main>
    </div>

    <!-- Mobile MD3 Bottom Navigation Bar -->
    <nav
      class="md:hidden h-20 shrink-0 bg-md-surface-container border-t border-md-outline-variant/50 grid grid-cols-6 items-center px-1 select-none"
    >
      <RouterLink
        v-for="item in navItems"
        :key="item.to"
        :to="item.to"
        class="flex flex-col items-center justify-center gap-1 py-1"
      >
        <div
          class="w-12 h-8 rounded-full flex items-center justify-center transition-colors"
          :class="
            route.path === item.to
              ? 'bg-md-secondary-container text-md-on-secondary-container'
              : 'text-md-on-surface-variant'
          "
        >
          <component :is="item.icon" class="w-5 h-5" />
        </div>
        <span
          class="text-[11px] font-medium truncate max-w-full"
          :class="
            route.path === item.to
              ? 'text-md-on-surface font-semibold'
              : 'text-md-on-surface-variant'
          "
        >
          {{ item.shortLabel }}
        </span>
      </RouterLink>
    </nav>
  </div>
</template>
