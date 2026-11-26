<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  Activity,
  Bot,
  Cpu,
  HardDrive,
  Layers,
  Network,
  Plus,
  QrCode,
  RefreshCw,
  Sparkles,
  TerminalSquare,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { SystemSnapshot } from '../api/types'
import {
  appStore,
  pushToast,
  refreshAccountsAndConnections,
} from '../stores/app'

const router = useRouter()

const system = ref<SystemSnapshot | null>(null)
const creatingSandbox = ref(false)
const refreshing = ref(false)
let pollTimer: number | null = null

const onlineAccounts = computed(() =>
  appStore.accounts.filter((a) => a.status === 'online'),
)

const implementedProtocols = computed(() =>
  appStore.protocols.filter((p) => p.implemented),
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

function adapterStatusClass(status: string): string {
  switch (status) {
    case 'ok':
      return 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
    case 'warn':
      return 'bg-amber-500/20 text-amber-800 dark:text-amber-200'
    case 'disabled':
      return 'bg-md-surface text-md-on-surface-variant'
    case 'down':
    default:
      return 'bg-md-error-container text-md-on-error-container'
  }
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let val = bytes
  let idx = 0
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024
    idx += 1
  }
  return `${val.toFixed(idx === 0 ? 0 : 1)} ${units[idx]}`
}

function formatDuration(sec: number): string {
  if (!sec || sec < 0) return '0s'
  const d = Math.floor(sec / 86400)
  const h = Math.floor((sec % 86400) / 3600)
  const m = Math.floor((sec % 3600) / 60)
  const s = Math.floor(sec % 60)
  if (d > 0) return `${d}d ${h}h ${m}m`
  if (h > 0) return `${h}h ${m}m ${s}s`
  if (m > 0) return `${m}m ${s}s`
  return `${s}s`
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
        nickname: `XBot-沙盒-${appStore.accounts.length + 1}`,
        autoConnect: true,
        settings: {},
      }),
    })
    await refreshAccountsAndConnections()
    pushToast('已创建并上线 Sandbox 仿真机器人实例', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '创建沙盒实例失败', 'error')
  } finally {
    creatingSandbox.value = false
  }
}

onMounted(async () => {
  await handleRefreshAll()
  pollTimer = window.setInterval(fetchTelemetry, 5000)
})

onUnmounted(() => {
  if (pollTimer !== null) {
    window.clearInterval(pollTimer)
  }
})
</script>

<template>
  <div class="space-y-6">
    <!-- Top Banner & Quick Actions -->
    <section
      class="rounded-[24px] bg-md-primary-container text-md-on-primary-container p-6 flex flex-col lg:flex-row lg:items-center justify-between gap-5"
    >
      <div class="space-y-1.5">
        <div class="inline-flex items-center gap-1.5 md-label-medium opacity-85">
          <Sparkles class="w-4 h-4" />
          <span>DDD 六边形架构 · 北向 OneBot v11 统一网关</span>
        </div>
        <h2 class="md-headline-small">XBot 多协议控制台总览</h2>
        <p class="md-body-medium opacity-85 max-w-2xl">
          对外完整提供 OneBot v11 HTTP / SSE / Webhook / 正反向 WebSocket 接口，对内通过
          <code class="font-mono">ProtocolSession</code> 端口解耦任意即时通讯协议实现。
        </p>
      </div>

      <div class="flex flex-wrap items-center gap-2.5 shrink-0">
        <button
          type="button"
          class="md-btn-filled"
          @click="router.push({ path: '/accounts', query: { create: 'qq' } })"
        >
          <QrCode class="w-4 h-4" />
          <span>接入 QQ 实例</span>
        </button>
        <button
          type="button"
          class="md-btn-tonal !bg-md-surface/85 !text-md-on-surface"
          :disabled="creatingSandbox"
          @click="quickCreateSandbox"
        >
          <Plus class="w-4 h-4" />
          <span>{{ creatingSandbox ? '创建中...' : '快速创建沙盒实例' }}</span>
        </button>
        <button
          type="button"
          class="md-btn-tonal"
          @click="router.push('/debug')"
        >
          <TerminalSquare class="w-4 h-4" />
          <span>调试控制台</span>
        </button>
        <button
          type="button"
          class="md-icon-btn !bg-md-surface/60"
          title="立即刷新"
          :disabled="refreshing"
          @click="handleRefreshAll"
        >
          <RefreshCw class="w-4 h-4" :class="refreshing ? 'animate-spin' : ''" />
        </button>
      </div>
    </section>

    <!-- 4 KPI MD3 Elevated Cards -->
    <section class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4">
      <div class="md-card-elevated p-5 space-y-2">
        <div class="flex items-center justify-between text-md-on-surface-variant">
          <span class="md-label-large">在线机器人实例</span>
          <Bot class="w-5 h-5 text-md-primary" />
        </div>
        <div class="md-headline-medium tabular-nums">
          {{ onlineAccounts.length }}
          <span class="md-body-medium text-md-on-surface-variant">
            / {{ appStore.accounts.length }}
          </span>
        </div>
        <div class="md-body-small text-md-on-surface-variant">
          支持多实例独立端口与会话隔离
        </div>
      </div>

      <div class="md-card-elevated p-5 space-y-2">
        <div class="flex items-center justify-between text-md-on-surface-variant">
          <span class="md-label-large">南向协议适配器</span>
          <Layers class="w-5 h-5 text-md-primary" />
        </div>
        <div class="md-headline-medium tabular-nums">
          {{ implementedProtocols.length }}
          <span class="md-body-medium text-md-on-surface-variant">
            / {{ appStore.protocols.length }} 已就绪
          </span>
        </div>
        <div class="md-body-small text-md-on-surface-variant">
          内置 Sandbox 仿真与 QQ (NTQQ Linux/PC)
        </div>
      </div>

      <div class="md-card-elevated p-5 space-y-2">
        <div class="flex items-center justify-between text-md-on-surface-variant">
          <span class="md-label-large">OneBot 网络节点</span>
          <Network class="w-5 h-5 text-md-primary" />
        </div>
        <div class="md-headline-medium tabular-nums">
          {{ adapterStats.active }}
          <span class="md-body-medium text-md-on-surface-variant">
            / {{ adapterStats.total }} 活跃
          </span>
        </div>
        <div class="md-body-small text-md-on-surface-variant">
          HTTP · SSE · Webhook · 正/反向 WS
        </div>
      </div>

      <div class="md-card-elevated p-5 space-y-2">
        <div class="flex items-center justify-between text-md-on-surface-variant">
          <span class="md-label-large">网关运行时长</span>
          <Activity class="w-5 h-5 text-md-primary" />
        </div>
        <div class="md-headline-medium tabular-nums">
          {{ system ? formatDuration(system.processUptime) : '--' }}
        </div>
        <div class="md-body-small text-md-on-surface-variant truncate">
          RSS {{ system ? formatBytes(system.runtime.rssBytes) : '--' }} · Rust
          {{ system?.runtime.rustVersion || '--' }}
        </div>
      </div>
    </section>

    <!-- Two Column Main Panels -->
    <section class="grid grid-cols-1 lg:grid-cols-12 gap-5">
      <!-- Left: Registered Southbound Protocols & Instances -->
      <div class="lg:col-span-7 space-y-5">
        <div class="md-card-outlined p-5 space-y-4">
          <div class="flex items-center justify-between">
            <div>
              <h3 class="md-title-medium">已注册南向协议端口 (ProtocolRegistry)</h3>
              <p class="md-body-small text-md-on-surface-variant">
                通过实现 <code class="font-mono">ProtocolFactory</code> 注册到应用编排层
              </p>
            </div>
            <button
              type="button"
              class="md-btn-text"
              @click="router.push('/accounts')"
            >
              管理实例
            </button>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div
              v-for="proto in appStore.protocols"
              :key="proto.id"
              class="md-card-tonal p-4 space-y-2"
            >
              <div class="flex items-center justify-between gap-2">
                <div class="flex items-center gap-2 min-w-0">
                  <span class="md-title-small truncate">{{ proto.displayName }}</span>
                  <code
                    class="px-2 py-0.5 rounded-md bg-md-surface text-md-on-surface-variant font-mono text-[11px]"
                  >
                    {{ proto.id }}
                  </code>
                </div>
                <span
                  class="px-2.5 py-0.5 rounded-full md-label-small shrink-0"
                  :class="
                    proto.implemented
                      ? 'bg-md-primary-container text-md-on-primary-container'
                      : 'bg-md-tertiary-container text-md-on-tertiary-container'
                  "
                >
                  {{ proto.badge }}
                </span>
              </div>
              <p class="md-body-small text-md-on-surface-variant leading-relaxed">
                {{ proto.summary }}
              </p>
            </div>
          </div>
        </div>

        <div class="md-card-outlined p-5 space-y-4">
          <div class="flex items-center justify-between">
            <h3 class="md-title-medium">机器人实例列表</h3>
            <span class="md-label-medium text-md-on-surface-variant tabular-nums">
              共 {{ appStore.accounts.length }} 个实例
            </span>
          </div>

          <div
            v-if="appStore.accounts.length === 0"
            class="py-8 text-center md-body-medium text-md-on-surface-variant border border-dashed border-md-outline-variant rounded-2xl"
          >
            暂无机器人实例，可点击上方「接入 QQ 实例」扫码登录，或「快速创建沙盒实例」体验完整 OneBot v11 管线。
          </div>

          <div v-else class="space-y-2.5">
            <div
              v-for="acc in appStore.accounts"
              :key="acc.botId"
              class="flex items-center justify-between gap-3 p-3.5 rounded-2xl bg-md-surface-container-low"
            >
              <div class="flex items-center gap-3 min-w-0">
                <img
                  :src="`/avatar/${acc.botId}`"
                  :alt="acc.nickname"
                  class="w-10 h-10 rounded-full bg-md-secondary-container object-cover shrink-0"
                />
                <div class="min-w-0">
                  <div class="flex items-center gap-2">
                    <span class="md-title-small truncate">{{ acc.nickname }}</span>
                    <span
                      class="px-2 py-0.5 rounded-md bg-md-secondary-container text-md-on-secondary-container md-label-small"
                    >
                      {{ acc.protocolName }}
                    </span>
                  </div>
                  <div class="md-body-small text-md-on-surface-variant font-mono tabular-nums">
                    ID: {{ acc.botId }}
                  </div>
                </div>
              </div>

              <div class="flex items-center gap-2 shrink-0">
                <span
                  class="inline-flex items-center gap-1.5 px-3 py-1 rounded-full md-label-small"
                  :class="
                    acc.status === 'online'
                      ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                      : acc.status === 'error'
                        ? 'bg-md-error-container text-md-on-error-container'
                        : 'bg-md-surface-container-highest text-md-on-surface-variant'
                  "
                  :title="acc.lastError"
                >
                  <span
                    class="w-2 h-2 rounded-full"
                    :class="
                      acc.status === 'online'
                        ? 'bg-emerald-500'
                        : acc.status === 'error'
                          ? 'bg-md-error'
                          : 'bg-md-outline'
                    "
                  />
                  {{ acc.status === 'online' ? '在线' : acc.status === 'error' ? '异常' : '离线' }}
                </span>
                <button
                  type="button"
                  class="md-btn-text !h-8 !px-3"
                  @click="router.push({ path: '/config', query: { botId: acc.botId } })"
                >
                  网关配置
                </button>
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- Right: Host Telemetry & OneBot Adapter Health -->
      <div class="lg:col-span-5 space-y-5">
        <div class="md-card-outlined p-5 space-y-4">
          <div class="flex items-center justify-between">
            <h3 class="md-title-medium">宿主机遥测</h3>
            <span class="md-label-small text-md-on-surface-variant font-mono">
              {{ system ? `${system.distro} · ${system.arch}` : '加载中...' }}
            </span>
          </div>

          <div v-if="system" class="space-y-4">
            <div class="space-y-1.5">
              <div class="flex items-center justify-between md-body-small">
                <span class="flex items-center gap-1.5 font-medium">
                  <Cpu class="w-4 h-4 text-md-primary" />
                  CPU 负载 ({{ system.cpu.cores }} 核)
                </span>
                <span class="font-mono tabular-nums">
                  {{ system.cpu.usagePercent.toFixed(1) }}%
                </span>
              </div>
              <div class="h-2 rounded-full bg-md-surface-container-highest overflow-hidden">
                <div
                  class="h-full rounded-full bg-md-primary transition-all duration-300"
                  :style="{ width: `${Math.min(100, Math.max(2, system.cpu.usagePercent))}%` }"
                />
              </div>
              <div class="md-body-small text-md-on-surface-variant truncate">
                {{ system.cpu.model }} · Load {{ system.cpu.loadAvg.map((n) => n.toFixed(2)).join(' / ') }}
              </div>
            </div>

            <div class="space-y-1.5">
              <div class="flex items-center justify-between md-body-small">
                <span class="flex items-center gap-1.5 font-medium">
                  <HardDrive class="w-4 h-4 text-md-primary" />
                  系统内存
                </span>
                <span class="font-mono tabular-nums">
                  {{ formatBytes(system.memory.used) }} / {{ formatBytes(system.memory.total) }}
                </span>
              </div>
              <div class="h-2 rounded-full bg-md-surface-container-highest overflow-hidden">
                <div
                  class="h-full rounded-full bg-md-primary transition-all duration-300"
                  :style="{ width: `${Math.min(100, Math.max(2, system.memory.usagePercent))}%` }"
                />
              </div>
              <div class="md-body-small text-md-on-surface-variant tabular-nums">
                主机名 {{ system.hostname }} · PID {{ system.runtime.pid }}
              </div>
            </div>
          </div>
        </div>

        <div class="md-card-outlined p-5 space-y-4">
          <div class="flex items-center justify-between">
            <h3 class="md-title-medium">北向 OneBot 适配器状态</h3>
            <button type="button" class="md-btn-text" @click="router.push('/config')">
              编辑网络
            </button>
          </div>

          <div
            v-if="appStore.connections.length === 0"
            class="py-6 text-center md-body-small text-md-on-surface-variant"
          >
            创建实例后在此查看各 HTTP / WebSocket 节点运行健康度
          </div>

          <div v-else class="space-y-3">
            <div
              v-for="conn in appStore.connections"
              :key="conn.botId"
              class="md-card-tonal p-3.5 space-y-2"
            >
              <div class="flex items-center justify-between">
                <span class="md-title-small">{{ conn.nickname }} (#{{ conn.botId }})</span>
                <span class="md-label-small font-mono text-md-on-surface-variant">
                  {{ conn.protocol }}
                </span>
              </div>
              <div
                v-if="conn.adapters.length === 0"
                class="md-body-small text-md-on-surface-variant"
              >
                未启用监听器（可在「OneBot 网关」页面开启 HTTP 或 WS 节点）
              </div>
              <div v-else class="flex flex-wrap gap-1.5">
                <span
                  v-for="ad in conn.adapters"
                  :key="`${ad.kind}-${ad.name}`"
                  class="px-2.5 py-1 rounded-lg md-label-small font-mono"
                  :class="adapterStatusClass(ad.status)"
                  :title="ad.lastError ? `${ad.detail} — ${ad.lastError}` : ad.detail"
                >
                  {{ ad.name }} · {{ ad.status }}
                </span>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  </div>
</template>
