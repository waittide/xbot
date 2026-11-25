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
  Pin,
  PinOff,
  Menu,
  X,
  Sparkles,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import { appStore, pushToast, saveAppearance, setAuthSession } from '../stores/app'

const route = useRoute()
const router = useRouter()

const hoverExpanded = ref(false)
const mobileOpen = ref(false)

const isExpanded = computed(
  () => appStore.appearance.sidebarPinned || hoverExpanded.value,
)

const navItems = [
  { to: '/', name: 'overview', label: '总览', icon: LayoutDashboard },
  { to: '/accounts', name: 'accounts', label: '账号实例', icon: Users },
  { to: '/config', name: 'config', label: '节点配置', icon: Network },
  { to: '/logs', name: 'logs', label: '实时日志', icon: ScrollText },
  { to: '/debug', name: 'debug', label: '调试控制台', icon: TerminalSquare },
  { to: '/settings', name: 'settings', label: '系统设置', icon: Settings },
]

const onlineCount = computed(
  () => appStore.accounts.filter((a) => a.status === 'online').length,
)

function toggleDark() {
  const next = appStore.appearance.mode === 'dark' ? 'light' : 'dark'
  void saveAppearance({ mode: next })
}

function togglePin() {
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
  <div class="h-dvh flex bg-sidebar text-foreground overflow-hidden">
    <!-- Desktop Hover-Peek Seamless Sidebar -->
    <aside
      class="hidden md:flex flex-col shrink-0 transition-[width] duration-200 ease-out select-none py-3 px-2.5"
      :class="isExpanded ? 'w-60' : 'w-16'"
      @mouseenter="hoverExpanded = true"
      @mouseleave="hoverExpanded = false"
    >
      <div class="flex items-center justify-between px-2 h-12 mb-2">
        <div class="flex items-center gap-2.5 overflow-hidden">
          <div
            class="w-8 h-8 rounded-xl bg-primary text-primary-fg flex items-center justify-center shrink-0 shadow-sm"
          >
            <Sparkles class="w-4 h-4" />
          </div>
          <div v-if="isExpanded" class="truncate">
            <div class="font-semibold text-sm leading-tight tracking-tight">
              SnowLagrange
            </div>
            <div class="text-[11px] text-muted-fg">NTQQ · OneBot v11</div>
          </div>
        </div>
        <button
          v-if="isExpanded"
          type="button"
          class="p-1.5 rounded-lg text-muted-fg hover:text-foreground hover:bg-accent transition cursor-pointer"
          :title="appStore.appearance.sidebarPinned ? '取消固定侧栏' : '固定侧栏'"
          @click="togglePin"
        >
          <PinOff v-if="appStore.appearance.sidebarPinned" class="w-3.5 h-3.5" />
          <Pin v-else class="w-3.5 h-3.5" />
        </button>
      </div>

      <nav class="flex-1 flex flex-col gap-1">
        <RouterLink
          v-for="item in navItems"
          :key="item.to"
          :to="item.to"
          class="flex items-center gap-3 px-2.5 py-2.5 rounded-xl text-sm font-medium transition-all active:scale-[0.98]"
          :class="
            route.path === item.to
              ? 'bg-primary text-primary-fg shadow-sm'
              : 'text-muted-fg hover:text-foreground hover:bg-accent'
          "
        >
          <component :is="item.icon" class="w-4.5 h-4.5 shrink-0" />
          <span v-if="isExpanded" class="truncate">{{ item.label }}</span>
          <span
            v-if="isExpanded && item.name === 'accounts' && onlineCount > 0"
            class="ml-auto text-[11px] px-1.5 py-0.5 rounded-full tabular-nums"
            :class="
              route.path === item.to
                ? 'bg-white/20 text-white'
                : 'bg-primary/15 text-primary'
            "
          >
            {{ onlineCount }}
          </span>
        </RouterLink>
      </nav>

      <div v-if="isExpanded" class="px-2.5 pt-3 border-t border-border/60 text-xs text-muted-fg">
        <div class="flex items-center justify-between">
          <span>Rust Protocol Core</span>
          <span class="tabular-nums font-mono">v0.1.0</span>
        </div>
      </div>
    </aside>

    <!-- Mobile Drawer Overlay -->
    <div
      v-if="mobileOpen"
      class="fixed inset-0 z-40 bg-black/40 backdrop-blur-xs md:hidden"
      @click="mobileOpen = false"
    >
      <aside
        class="w-64 h-full bg-sidebar p-4 flex flex-col gap-2"
        @click.stop
      >
        <div class="flex items-center justify-between mb-3">
          <div class="flex items-center gap-2 font-semibold">
            <Sparkles class="w-4 h-4 text-primary" />
            <span>SnowLagrange</span>
          </div>
          <button type="button" class="p-1" @click="mobileOpen = false">
            <X class="w-5 h-5" />
          </button>
        </div>
        <RouterLink
          v-for="item in navItems"
          :key="item.to"
          :to="item.to"
          class="flex items-center gap-3 px-3 py-2.5 rounded-xl text-sm font-medium"
          :class="
            route.path === item.to
              ? 'bg-primary text-primary-fg'
              : 'text-muted-fg hover:bg-accent'
          "
          @click="mobileOpen = false"
        >
          <component :is="item.icon" class="w-4 h-4" />
          <span>{{ item.label }}</span>
        </RouterLink>
      </aside>
    </div>

    <!-- Main Inset Rounded Canvas -->
    <div
      class="flex-1 flex flex-col min-w-0 bg-background md:rounded-tl-2xl md:mt-1.5 md:shadow-[0_0_20px_-6px_rgb(0_0_0/0.14)] border-t border-l border-border/60 overflow-hidden"
    >
      <!-- TopBar -->
      <header
        class="h-15 shrink-0 px-4 md:px-6 border-b border-border/70 flex items-center justify-between bg-card/50 backdrop-blur-md"
      >
        <div class="flex items-center gap-3 min-w-0">
          <button
            type="button"
            class="md:hidden p-2 rounded-lg hover:bg-accent"
            @click="mobileOpen = true"
          >
            <Menu class="w-5 h-5" />
          </button>
          <div class="truncate">
            <h1 class="text-base font-semibold leading-tight truncate">
              {{ (route.meta.title as string) || '控制台' }}
            </h1>
            <p class="text-xs text-muted-fg truncate hidden sm:block">
              {{ (route.meta.subtitle as string) || '' }}
            </p>
          </div>
        </div>

        <div class="flex items-center gap-2">
          <!-- Password change warning pill -->
          <RouterLink
            v-if="appStore.mustChangePassword"
            to="/settings"
            class="hidden sm:inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-xs font-medium bg-amber-500/15 text-amber-700 dark:text-amber-300 border border-amber-500/30"
          >
            初始密码待修改
          </RouterLink>

          <!-- Live SSE connection status pill -->
          <div
            class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-xs border border-border bg-muted/60"
          >
            <span
              class="w-2 h-2 rounded-full"
              :class="{
                'bg-emerald-500 animate-pulse': appStore.sseStatus === 'connected',
                'bg-amber-500 animate-pulse': appStore.sseStatus === 'reconnecting',
                'bg-rose-500': appStore.sseStatus === 'disconnected',
              }"
            />
            <span class="text-muted-fg">
              {{
                appStore.sseStatus === 'connected'
                  ? '实时流已连接'
                  : appStore.sseStatus === 'reconnecting'
                    ? '重连中'
                    : '未连接'
              }}
            </span>
          </div>

          <button
            type="button"
            class="p-2 rounded-xl hover:bg-accent text-muted-fg hover:text-foreground transition cursor-pointer"
            title="切换浅色/深色主题"
            @click="toggleDark"
          >
            <Moon v-if="appStore.appearance.mode !== 'dark'" class="w-4 h-4" />
            <Sun v-else class="w-4 h-4" />
          </button>

          <button
            type="button"
            class="p-2 rounded-xl hover:bg-rose-500/15 text-muted-fg hover:text-rose-600 dark:hover:text-rose-400 transition cursor-pointer"
            title="退出登录"
            @click="handleLogout"
          >
            <LogOut class="w-4 h-4" />
          </button>
        </div>
      </header>

      <!-- Page Body -->
      <main class="flex-1 overflow-y-auto p-4 md:p-6">
        <slot />
      </main>
    </div>
  </div>
</template>
