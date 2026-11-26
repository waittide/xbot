<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  Activity,
  Bot,
  ChevronRight,
  Cpu,
  HardDrive,
  Network,
  Plus,
  QrCode,
  RefreshCw,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { AdapterRuntimeStatus, SystemSnapshot } from '../api/types'
import {
  appStore,
  ensureAccountsLoaded,
  pushToast,
  refreshAccountsAndConnections,
} from '../stores/app'
import {
  adapterBadgeClass,
  botStatusBadge,
  formatBytes,
  formatDuration,
} from '../utils/format'

const router = useRouter()

const system = ref<SystemSnapshot | null>(null)
const creatingSandbox = ref(false)
const refreshing = ref(false)
let pollTimer: number | null = null

const onlineCount = computed(
  () => appStore.accounts.filter((a) => a.status === 'online').length,
)

const adapterStats = computed(() => {
  let active = 0
  let total = 0
  for (const conn of appStore.connections) {
    for (const ad of conn.adapters) {
      total += 1
      if (ad.status === 'ok') active += 1
    }
  }
  return { active, total }
})

function adaptersForBot(botId: string): AdapterRuntimeStatus[] {
  return appStore.connections.find((c) => c.botId === botId)?.adapters || []
}

async function fetchTelemetry() {
  try {
    system.value = await apiFetch<SystemSnapshot>('/api/system')
  } catch {
    // ignore transient poll error
  }
}

async function handleRefreshAll() {
  refreshing.value = true
  try {
    await Promise.all([refreshAccountsAndConnections(), fetchTelemetry()])
  } finally {
    refreshing.value = false
  }
}

async function quickCreateSandbox() {
  creatingSandbox.value = true
  try {
    await apiFetch('/api/accounts', {
      method: 'POST',
      body: JSON.stringify({
        protocol: 'sandbox',
        nickname: `Sandbox-${appStore.accounts.length + 1}`,
        autoConnect: true,
        settings: {},
      }),
    })
    await refreshAccountsAndConnections()
    pushToast('已创建并上线沙盒实例', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '创建沙盒实例失败', 'error')
  } finally {
    creatingSandbox.value = false
  }
}

onMounted(async () => {
  await Promise.all([ensureAccountsLoaded(), fetchTelemetry()])
  pollTimer = window.setInterval(fetchTelemetry, 5000)
})

onUnmounted(() => {
  if (pollTimer !== null) {
    window.clearInterval(pollTimer)
  }
})
</script>

<template>
  <div class="space-y-5">
    <!-- Quick Action Bar -->
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex flex-wrap items-center gap-2">
        <button
          type="button"
          class="md-btn-filled md-btn-sm"
          @click="router.push({ path: '/accounts', query: { create: 'qq' } })"
        >
          <QrCode class="w-4 h-4" />
          <span>接入 QQ</span>
        </button>
        <button
          type="button"
          class="md-btn-tonal md-btn-sm"
          :disabled="creatingSandbox"
          @click="quickCreateSandbox"
        >
          <Plus class="w-4 h-4" />
          <span>{{ creatingSandbox ? '创建中...' : '新建沙盒' }}</span>
        </button>
      </div>

      <button
        type="button"
        class="md-icon-btn"
        title="刷新状态"
        :disabled="refreshing"
        @click="handleRefreshAll"
      >
        <RefreshCw class="w-4 h-4" :class="refreshing ? 'animate-spin' : ''" />
      </button>
    </div>

    <!-- 3 Core Runtime Metrics -->
    <section class="grid grid-cols-1 sm:grid-cols-3 gap-3">
      <div class="md-pane p-4 space-y-1.5">
        <div class="flex items-center justify-between text-md-on-surface-variant">
          <span class="md-label">在线实例</span>
          <Bot class="w-4 h-4 text-md-primary" />
        </div>
        <div class="md-headline tabular-nums">
          {{ onlineCount }}
          <span class="md-body text-md-on-surface-variant">/ {{ appStore.accounts.length }}</span>
        </div>
      </div>

      <div class="md-pane p-4 space-y-1.5">
        <div class="flex items-center justify-between text-md-on-surface-variant">
          <span class="md-label">活跃网关节点</span>
          <Network class="w-4 h-4 text-md-primary" />
        </div>
        <div class="md-headline tabular-nums">
          {{ adapterStats.active }}
          <span class="md-body text-md-on-surface-variant">/ {{ adapterStats.total }}</span>
        </div>
      </div>

      <div class="md-pane p-4 space-y-1.5">
        <div class="flex items-center justify-between text-md-on-surface-variant">
          <span class="md-label">运行时长</span>
          <Activity class="w-4 h-4 text-md-primary" />
        </div>
        <div class="md-headline tabular-nums">
          {{ system ? formatDuration(system.processUptime) : '--' }}
        </div>
        <div v-if="system" class="md-caption truncate tabular-nums">
          RSS {{ formatBytes(system.runtime.rssBytes) }} · PID {{ system.runtime.pid }}
        </div>
      </div>
    </section>

    <!-- Main Content: Unified Bot & Gateway List + Host Telemetry -->
    <section class="grid grid-cols-1 lg:grid-cols-12 gap-5 items-start">
      <div class="lg:col-span-7 space-y-2.5">
        <div class="flex items-center justify-between px-1">
          <h2 class="md-title">实例与网关</h2>
          <button
            type="button"
            class="md-btn-text md-btn-sm"
            @click="router.push('/accounts')"
          >
            全部实例
          </button>
        </div>

        <div
          v-if="appStore.accounts.length === 0"
          class="md-pane p-8 text-center space-y-2"
        >
          <div class="md-body text-md-on-surface-variant">暂无机器人实例</div>
          <p class="md-caption">点击上方「接入 QQ」扫码登录，或「新建沙盒」快速验证网关管线</p>
        </div>

        <div v-else class="md-list">
          <div
            v-for="acc in appStore.accounts"
            :key="acc.botId"
            class="md-list-row hover:bg-md-on-surface/4 transition-colors cursor-pointer"
            @click="router.push({ path: '/config', query: { botId: acc.botId } })"
          >
            <div class="flex items-center gap-3 min-w-0">
              <img
                :src="`/avatar/${acc.botId}`"
                :alt="acc.nickname"
                class="w-9 h-9 rounded-full bg-md-secondary-container object-cover shrink-0"
              />
              <div class="min-w-0 space-y-0.5">
                <div class="flex items-center gap-2">
                  <span class="md-title truncate">{{ acc.nickname }}</span>
                  <span class="md-caption font-mono tabular-nums">#{{ acc.botId }}</span>
                </div>
                <div class="flex flex-wrap items-center gap-1.5">
                  <span class="md-caption">{{ acc.protocolName }}</span>
                  <template v-if="adaptersForBot(acc.botId).length > 0">
                    <span class="md-caption">·</span>
                    <span
                      v-for="ad in adaptersForBot(acc.botId)"
                      :key="`${ad.kind}-${ad.name}`"
                      class="md-badge font-mono"
                      :class="adapterBadgeClass(ad.status)"
                      :title="ad.lastError ? `${ad.detail} — ${ad.lastError}` : ad.detail"
                    >
                      {{ ad.name }}
                    </span>
                  </template>
                </div>
              </div>
            </div>

            <div class="flex items-center gap-2 shrink-0">
              <span
                class="md-badge"
                :class="botStatusBadge(acc.status, acc.protocolImplemented).cls"
                :title="acc.lastError"
              >
                <span
                  class="w-1.5 h-1.5 rounded-full"
                  :class="botStatusBadge(acc.status, acc.protocolImplemented).dotCls"
                />
                {{ botStatusBadge(acc.status, acc.protocolImplemented).label }}
              </span>
              <ChevronRight class="w-4 h-4 text-md-on-surface-variant" />
            </div>
          </div>
        </div>
      </div>

      <div class="lg:col-span-5 space-y-2.5">
        <div class="flex items-center justify-between px-1">
          <h2 class="md-title">系统资源</h2>
          <span v-if="system" class="md-caption font-mono">
            {{ system.distro }} · {{ system.arch }}
          </span>
        </div>

        <div class="md-pane p-4 space-y-4">
          <template v-if="system">
            <div class="space-y-1.5">
              <div class="flex items-center justify-between md-body">
                <span class="flex items-center gap-1.5">
                  <Cpu class="w-4 h-4 text-md-primary" />
                  <span>CPU ({{ system.cpu.cores }} 核)</span>
                </span>
                <span class="font-mono tabular-nums">
                  {{ system.cpu.usagePercent.toFixed(1) }}%
                </span>
              </div>
              <div class="h-1.5 rounded-full bg-md-surface-container-highest overflow-hidden">
                <div
                  class="h-full rounded-full bg-md-primary transition-all duration-300"
                  :style="{ width: `${Math.min(100, Math.max(2, system.cpu.usagePercent))}%` }"
                />
              </div>
              <div class="md-caption truncate tabular-nums">
                Load {{ system.cpu.loadAvg.map((n) => n.toFixed(2)).join(' / ') }}
              </div>
            </div>

            <div class="space-y-1.5">
              <div class="flex items-center justify-between md-body">
                <span class="flex items-center gap-1.5">
                  <HardDrive class="w-4 h-4 text-md-primary" />
                  <span>内存</span>
                </span>
                <span class="font-mono tabular-nums">
                  {{ formatBytes(system.memory.used) }} / {{ formatBytes(system.memory.total) }}
                </span>
              </div>
              <div class="h-1.5 rounded-full bg-md-surface-container-highest overflow-hidden">
                <div
                  class="h-full rounded-full bg-md-primary transition-all duration-300"
                  :style="{ width: `${Math.min(100, Math.max(2, system.memory.usagePercent))}%` }"
                />
              </div>
              <div class="md-caption truncate">
                {{ system.hostname }} · Rust {{ system.runtime.rustVersion }}
              </div>
            </div>
          </template>

          <div v-else class="py-4 text-center md-caption">加载中...</div>
        </div>
      </div>
    </section>
  </div>
</template>
