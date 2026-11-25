<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  Activity,
  Users,
  Network,
  Server,
  Clock,
  Cpu,
  HardDrive,
  QrCode,
  FlaskConical,
  ArrowRight,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { SystemSnapshot } from '../api/types'
import { appStore, pushToast, refreshAccountsAndConnections } from '../stores/app'

const router = useRouter()
const sys = ref<SystemSnapshot | null>(null)
const creatingSandbox = ref(false)
let pollTimer: number | null = null

const onlineAccounts = computed(() =>
  appStore.accounts.filter((a) => a.status === 'online'),
)

const flatAdapters = computed(() =>
  appStore.connections.flatMap((c) =>
    c.adapters.map((ad) => ({
      uin: c.uin,
      nickname: c.nickname,
      ...ad,
    })),
  ),
)

function formatDuration(secs: number): string {
  const d = Math.floor(secs / 86400)
  const h = Math.floor((secs % 86400) / 3600)
  const m = Math.floor((secs % 3600) / 60)
  if (d > 0) return `${d}天 ${h}时`
  if (h > 0) return `${h}时 ${m}分`
  return `${m}分 ${secs % 60}秒`
}

function formatBytes(bytes: number): string {
  if (bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let idx = 0
  let val = bytes
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024
    idx++
  }
  return `${val.toFixed(idx > 1 ? 1 : 0)} ${units[idx]}`
}

async function fetchSystem() {
  try {
    sys.value = await apiFetch<SystemSnapshot>('/api/system')
  } catch {
    // ignore transient error
  }
}

async function quickCreateSandbox() {
  creatingSandbox.value = true
  try {
    await apiFetch('/api/accounts/sandbox', {
      method: 'POST',
      body: JSON.stringify({ nickname: 'SnowLagrange-沙盒' }),
    })
    await refreshAccountsAndConnections()
    pushToast('已启动本地沙盒机器人，可直接配置节点或调试 API', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '创建失败', 'error')
  } finally {
    creatingSandbox.value = false
  }
}

onMounted(() => {
  void refreshAccountsAndConnections()
  void fetchSystem()
  pollTimer = window.setInterval(fetchSystem, 5000)
})

onUnmounted(() => {
  if (pollTimer !== null) clearInterval(pollTimer)
})
</script>

<template>
  <div class="space-y-5 max-w-7xl mx-auto">
    <!-- MD3 Primary Container Callout Banner when no bots exist -->
    <div
      v-if="appStore.accounts.length === 0"
      class="rounded-[24px] bg-md-primary-container text-md-on-primary-container p-6 flex flex-col md:flex-row md:items-center justify-between gap-5"
    >
      <div class="space-y-1.5">
        <div class="md-title-medium">欢迎使用 SnowLagrange 管理控制台</div>
        <p class="md-body-medium opacity-90 max-w-2xl">
          当前尚未添加机器人实例。你可以通过 NTQQ 协议扫码登录真实 QQ 账号，或一键启动免外网的本地沙盒机器人验证 OneBot v11 全链路能力。
        </p>
      </div>
      <div class="flex flex-wrap items-center gap-2.5 shrink-0">
        <button
          type="button"
          :disabled="creatingSandbox"
          class="md-btn-tonal !bg-md-surface-container-lowest !text-md-on-surface"
          @click="quickCreateSandbox"
        >
          <FlaskConical class="w-4 h-4 text-md-primary" />
          <span>{{ creatingSandbox ? '创建中...' : '创建沙盒机器人' }}</span>
        </button>
        <button
          type="button"
          class="md-btn-filled"
          @click="router.push('/accounts')"
        >
          <QrCode class="w-4 h-4" />
          <span>扫码接入账号</span>
        </button>
      </div>
    </div>

    <!-- MD3 5-Column Tonal Summary Metrics -->
    <div class="grid grid-cols-2 lg:grid-cols-5 gap-4">
      <div
        class="rounded-[20px] bg-md-primary text-md-on-primary p-5 flex flex-col justify-between shadow-[var(--md-elevation-1)]"
      >
        <div class="flex items-center justify-between md-label-large opacity-90">
          <span>网关状态</span>
          <Activity class="w-5 h-5" />
        </div>
        <div class="mt-4">
          <div class="md-headline-small">运行正常</div>
          <div class="md-body-small opacity-85 mt-0.5">OneBot v11 协议就绪</div>
        </div>
      </div>

      <div class="md-card-elevated p-5 flex flex-col justify-between">
        <div class="flex items-center justify-between">
          <span class="md-label-large text-md-on-surface-variant">在线实例</span>
          <div class="w-8 h-8 rounded-xl bg-md-secondary-container text-md-on-secondary-container flex items-center justify-center">
            <Users class="w-4 h-4" />
          </div>
        </div>
        <div class="mt-4">
          <div class="md-headline-small tabular-nums">
            {{ onlineAccounts.length }}
            <span class="md-body-medium text-md-on-surface-variant">
              / {{ appStore.accounts.length }}
            </span>
          </div>
          <div class="md-body-small text-md-on-surface-variant mt-0.5">多账号独立会话</div>
        </div>
      </div>

      <div class="md-card-elevated p-5 flex flex-col justify-between">
        <div class="flex items-center justify-between">
          <span class="md-label-large text-md-on-surface-variant">网络适配器</span>
          <div class="w-8 h-8 rounded-xl bg-md-secondary-container text-md-on-secondary-container flex items-center justify-center">
            <Network class="w-4 h-4" />
          </div>
        </div>
        <div class="mt-4">
          <div class="md-headline-small tabular-nums">{{ flatAdapters.length }}</div>
          <div class="md-body-small text-md-on-surface-variant mt-0.5">HTTP / Webhook / WS</div>
        </div>
      </div>

      <div class="md-card-elevated p-5 flex flex-col justify-between">
        <div class="flex items-center justify-between">
          <span class="md-label-large text-md-on-surface-variant">主机系统</span>
          <div class="w-8 h-8 rounded-xl bg-md-tertiary-container text-md-on-tertiary-container flex items-center justify-center">
            <Server class="w-4 h-4" />
          </div>
        </div>
        <div class="mt-4 truncate">
          <div class="md-title-medium truncate">{{ sys?.hostname || 'Linux' }}</div>
          <div class="md-body-small text-md-on-surface-variant truncate mt-0.5">
            {{ sys ? `${sys.distro} · ${sys.arch}` : '采集中...' }}
          </div>
        </div>
      </div>

      <div class="md-card-elevated p-5 flex flex-col justify-between col-span-2 lg:col-span-1">
        <div class="flex items-center justify-between">
          <span class="md-label-large text-md-on-surface-variant">运行时长</span>
          <div class="w-8 h-8 rounded-xl bg-md-secondary-container text-md-on-secondary-container flex items-center justify-center">
            <Clock class="w-4 h-4" />
          </div>
        </div>
        <div class="mt-4">
          <div class="md-title-medium tabular-nums">
            {{ sys ? formatDuration(sys.processUptime) : '--' }}
          </div>
          <div class="md-body-small text-md-on-surface-variant tabular-nums mt-0.5">
            主机在线 {{ sys ? formatDuration(sys.uptime) : '--' }}
          </div>
        </div>
      </div>
    </div>

    <!-- Middle 2-Column Section: Connections & Host Linear Progress -->
    <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
      <div class="md-card-outlined p-6 flex flex-col justify-between space-y-4">
        <div class="flex items-center justify-between">
          <div>
            <h2 class="md-title-medium">OneBot v11 节点连接</h2>
            <p class="md-body-small text-md-on-surface-variant mt-0.5">
              各账号启用的 HTTP / SSE / Webhook / WebSocket 监听器
            </p>
          </div>
          <button
            type="button"
            class="md-btn-text"
            @click="router.push('/config')"
          >
            <span>配置节点</span>
            <ArrowRight class="w-4 h-4" />
          </button>
        </div>

        <div
          v-if="flatAdapters.length === 0"
          class="py-10 text-center md-body-small text-md-on-surface-variant rounded-2xl bg-md-surface-container-low"
        >
          暂无已启用的网络节点，前往「节点配置」添加监听器
        </div>

        <div v-else class="space-y-2.5 max-h-64 overflow-y-auto pr-1">
          <div
            v-for="ad in flatAdapters"
            :key="`${ad.uin}-${ad.kind}-${ad.name}`"
            class="flex items-center justify-between px-4 py-3 rounded-2xl bg-md-surface-container-low"
          >
            <div class="min-w-0">
              <div class="md-title-small truncate">
                {{ ad.name }}
                <span class="text-md-on-surface-variant font-mono tabular-nums font-normal">
                  ({{ ad.uin }})
                </span>
              </div>
              <div class="md-body-small text-md-on-surface-variant font-mono truncate">
                {{ ad.detail }}
              </div>
            </div>
            <span
              class="px-3 py-1 rounded-full md-label-small shrink-0"
              :class="{
                'bg-md-primary-container text-md-on-primary-container': ad.status === 'ok',
                'bg-md-tertiary-container text-md-on-tertiary-container': ad.status === 'warn',
                'bg-md-error-container text-md-on-error-container': ad.status === 'down',
                'bg-md-surface-container-highest text-md-on-surface-variant':
                  ad.status === 'disabled',
              }"
            >
              {{
                ad.status === 'ok'
                  ? '运行中'
                  : ad.status === 'warn'
                    ? '重连中'
                    : ad.status === 'down'
                      ? '异常'
                      : '已停用'
              }}
            </span>
          </div>
        </div>
      </div>

      <!-- Host Resources with MD3 Linear Progress Indicators -->
      <div class="md-card-outlined p-6 space-y-5">
        <div>
          <h2 class="md-title-medium">主机与进程资源指标</h2>
          <p class="md-body-small text-md-on-surface-variant truncate mt-0.5">
            {{ sys?.cpu.model || '实时 CPU 负载与内存占用监控' }}
          </p>
        </div>

        <div class="space-y-4">
          <div class="space-y-2">
            <div class="flex items-center justify-between md-body-small">
              <span class="inline-flex items-center gap-2 text-md-on-surface-variant">
                <Cpu class="w-4 h-4 text-md-primary" />
                <span>
                  CPU 负载 ({{ sys?.cpu.cores || 0 }} 核 · Load
                  {{ sys?.cpu.loadAvg[0]?.toFixed(2) || '0.00' }})
                </span>
              </span>
              <span class="md-label-large tabular-nums">
                {{ sys?.cpu.usagePercent ?? 0 }}%
              </span>
            </div>
            <div class="h-2.5 rounded-full bg-md-secondary-container overflow-hidden">
              <div
                class="h-full rounded-full bg-md-primary transition-all duration-300"
                :style="{ width: `${Math.min(100, sys?.cpu.usagePercent ?? 0)}%` }"
              />
            </div>
          </div>

          <div class="space-y-2">
            <div class="flex items-center justify-between md-body-small">
              <span class="inline-flex items-center gap-2 text-md-on-surface-variant">
                <HardDrive class="w-4 h-4 text-md-tertiary" />
                <span>
                  系统内存 ({{
                    sys ? `${formatBytes(sys.memory.used)} / ${formatBytes(sys.memory.total)}` : '--'
                  }})
                </span>
              </span>
              <span class="md-label-large tabular-nums">
                {{ sys?.memory.usagePercent ?? 0 }}%
              </span>
            </div>
            <div class="h-2.5 rounded-full bg-md-tertiary-container overflow-hidden">
              <div
                class="h-full rounded-full bg-md-tertiary transition-all duration-300"
                :style="{ width: `${Math.min(100, sys?.memory.usagePercent ?? 0)}%` }"
              />
            </div>
          </div>

          <div class="grid grid-cols-3 gap-3 pt-1">
            <div class="p-3 rounded-2xl bg-md-surface-container-low">
              <div class="md-label-small text-md-on-surface-variant">进程 PID</div>
              <div class="md-title-small font-mono tabular-nums mt-1">
                {{ sys?.runtime.pid ?? '--' }}
              </div>
            </div>
            <div class="p-3 rounded-2xl bg-md-surface-container-low">
              <div class="md-label-small text-md-on-surface-variant">常驻内存 (RSS)</div>
              <div class="md-title-small tabular-nums mt-1">
                {{ sys ? formatBytes(sys.runtime.rssBytes) : '--' }}
              </div>
            </div>
            <div class="p-3 rounded-2xl bg-md-surface-container-low">
              <div class="md-label-small text-md-on-surface-variant">协议运行时</div>
              <div class="md-title-small font-mono mt-1">
                Rust {{ sys?.runtime.rustVersion || '2024' }}
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Loaded Bot Instances Section -->
    <div class="md-card-outlined p-6 space-y-4">
      <div class="flex items-center justify-between">
        <div>
          <h2 class="md-title-medium">已加载机器人实例</h2>
          <p class="md-body-small text-md-on-surface-variant mt-0.5">
            快速跳转至单账号网络节点配置或四合一调试控制台
          </p>
        </div>
        <button
          type="button"
          class="md-btn-text"
          @click="router.push('/accounts')"
        >
          <span>管理全部实例</span>
          <ArrowRight class="w-4 h-4" />
        </button>
      </div>

      <div
        v-if="appStore.accounts.length === 0"
        class="py-8 text-center md-body-small text-md-on-surface-variant rounded-2xl bg-md-surface-container-low"
      >
        暂无已加载账号实例
      </div>

      <div v-else class="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-4">
        <div
          v-for="acc in appStore.accounts"
          :key="acc.uin"
          class="p-4 rounded-2xl bg-md-surface-container-low flex items-center justify-between gap-3"
        >
          <div class="flex items-center gap-3.5 min-w-0">
            <img
              :src="`/avatar/${acc.uin}`"
              :alt="acc.nickname"
              class="w-12 h-12 rounded-full border border-md-outline-variant shrink-0 object-cover bg-md-surface-container-high"
            />
            <div class="min-w-0">
              <div class="flex items-center gap-2">
                <span class="md-title-small truncate">{{ acc.nickname }}</span>
                <span
                  class="px-2 py-0.5 rounded-full md-label-small"
                  :class="
                    acc.mode === 'sandbox'
                      ? 'bg-md-tertiary-container text-md-on-tertiary-container'
                      : 'bg-md-secondary-container text-md-on-secondary-container'
                  "
                >
                  {{ acc.mode === 'sandbox' ? '沙盒' : acc.protocol }}
                </span>
              </div>
              <div class="md-body-small text-md-on-surface-variant font-mono tabular-nums mt-0.5">
                {{ acc.uin }}
              </div>
            </div>
          </div>

          <div class="flex items-center gap-2 shrink-0">
            <button
              type="button"
              class="md-btn-tonal !h-9 !px-3.5 !text-xs"
              @click="router.push(`/config?uin=${acc.uin}`)"
            >
              配置
            </button>
            <button
              type="button"
              class="md-btn-filled !h-9 !px-3.5 !text-xs"
              @click="router.push(`/debug?uin=${acc.uin}`)"
            >
              调试
            </button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
