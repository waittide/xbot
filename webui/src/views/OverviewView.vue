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
  PlusCircle,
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
    pushToast('已启动在线沙盒测试机器人，可直接配置节点或调试动作', 'success')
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
    <!-- First-run Callout Banner -->
    <div
      v-if="appStore.accounts.length === 0"
      class="rounded-2xl border border-primary/30 bg-accent/60 p-5 flex flex-col sm:flex-row sm:items-center justify-between gap-4"
    >
      <div class="space-y-1">
        <div class="text-sm font-semibold text-primary">
          尚未接入任何 QQ 机器人实例
        </div>
        <p class="text-xs text-muted-fg">
          你可以通过 NTQQ 协议扫码登录真实 QQ 账号，也可以一键启动本地沙盒测试账号体验完整 OneBot v11 HTTP/WS 与动作调试台。
        </p>
      </div>
      <div class="flex flex-wrap items-center gap-2 shrink-0">
        <button
          type="button"
          :disabled="creatingSandbox"
          class="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-card border border-border hover:bg-muted transition cursor-pointer"
          @click="quickCreateSandbox"
        >
          <FlaskConical class="w-3.5 h-3.5 text-primary" />
          <span>{{ creatingSandbox ? '创建中...' : '一键创建沙盒机器人' }}</span>
        </button>
        <button
          type="button"
          class="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-primary text-primary-fg shadow-xs hover:opacity-95 transition cursor-pointer"
          @click="router.push('/accounts')"
        >
          <PlusCircle class="w-3.5 h-3.5" />
          <span>前往扫码接入</span>
        </button>
      </div>
    </div>

    <!-- 5 Stat Tiles -->
    <div class="grid grid-cols-2 lg:grid-cols-5 gap-3.5">
      <div class="p-4 rounded-xl bg-primary text-primary-fg shadow-sm flex flex-col justify-between">
        <div class="flex items-center justify-between text-xs opacity-85">
          <span>服务状态</span>
          <Activity class="w-4 h-4" />
        </div>
        <div class="mt-3">
          <div class="text-xl font-bold">运行正常</div>
          <div class="text-[11px] opacity-80 mt-0.5">OneBot v11 网关就绪</div>
        </div>
      </div>

      <div class="card-elevated p-4 flex flex-col justify-between">
        <div class="flex items-center justify-between text-xs text-muted-fg">
          <span>在线账号</span>
          <Users class="w-4 h-4 text-primary" />
        </div>
        <div class="mt-3">
          <div class="text-xl font-bold tabular-nums">
            {{ onlineAccounts.length }}
            <span class="text-sm font-normal text-muted-fg">/ {{ appStore.accounts.length }}</span>
          </div>
          <div class="text-[11px] text-muted-fg mt-0.5">多账号隔离会话</div>
        </div>
      </div>

      <div class="card-elevated p-4 flex flex-col justify-between">
        <div class="flex items-center justify-between text-xs text-muted-fg">
          <span>网络适配器</span>
          <Network class="w-4 h-4 text-primary" />
        </div>
        <div class="mt-3">
          <div class="text-xl font-bold tabular-nums">{{ flatAdapters.length }}</div>
          <div class="text-[11px] text-muted-fg mt-0.5">HTTP / Webhook / WS</div>
        </div>
      </div>

      <div class="card-elevated p-4 flex flex-col justify-between">
        <div class="flex items-center justify-between text-xs text-muted-fg">
          <span>主机环境</span>
          <Server class="w-4 h-4 text-primary" />
        </div>
        <div class="mt-3 truncate">
          <div class="text-base font-bold truncate">{{ sys?.hostname || 'Linux' }}</div>
          <div class="text-[11px] text-muted-fg truncate mt-0.5">
            {{ sys ? `${sys.distro} · ${sys.arch}` : '读取中...' }}
          </div>
        </div>
      </div>

      <div class="card-elevated p-4 flex flex-col justify-between col-span-2 lg:col-span-1">
        <div class="flex items-center justify-between text-xs text-muted-fg">
          <span>运行时长</span>
          <Clock class="w-4 h-4 text-primary" />
        </div>
        <div class="mt-3">
          <div class="text-base font-bold tabular-nums">
            {{ sys ? formatDuration(sys.processUptime) : '--' }}
          </div>
          <div class="text-[11px] text-muted-fg tabular-nums mt-0.5">
            系统已运行 {{ sys ? formatDuration(sys.uptime) : '--' }}
          </div>
        </div>
      </div>
    </div>

    <!-- Middle 2-Column Grid: Connections + Host Resources -->
    <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
      <!-- OneBot Connections Card -->
      <div class="card-elevated p-5 flex flex-col justify-between space-y-4">
        <div class="flex items-center justify-between">
          <div>
            <h2 class="text-sm font-semibold">OneBot v11 连接状态</h2>
            <p class="text-xs text-muted-fg">各账号启用的服务端与客户端网络节点</p>
          </div>
          <button
            type="button"
            class="text-xs text-primary hover:underline inline-flex items-center gap-1 cursor-pointer"
            @click="router.push('/config')"
          >
            <span>管理节点</span>
            <ArrowRight class="w-3.5 h-3.5" />
          </button>
        </div>

        <div v-if="flatAdapters.length === 0" class="py-8 text-center text-xs text-muted-fg">
          暂无已配置的 OneBot 网络节点，可在「节点配置」中按需添加
        </div>

        <div v-else class="space-y-2 max-h-60 overflow-y-auto pr-1">
          <div
            v-for="ad in flatAdapters"
            :key="`${ad.uin}-${ad.kind}-${ad.name}`"
            class="flex items-center justify-between p-2.5 rounded-xl bg-muted/50 border border-border/60 text-xs"
          >
            <div class="min-w-0">
              <div class="font-medium truncate">
                {{ ad.name }}
                <span class="text-muted-fg font-mono tabular-nums">({{ ad.uin }})</span>
              </div>
              <div class="text-[11px] text-muted-fg font-mono truncate">
                {{ ad.detail }}
              </div>
            </div>
            <span
              class="px-2 py-0.5 rounded-full text-[11px] font-medium shrink-0"
              :class="{
                'bg-emerald-500/15 text-emerald-600 dark:text-emerald-400': ad.status === 'ok',
                'bg-amber-500/15 text-amber-600 dark:text-amber-400': ad.status === 'warn',
                'bg-rose-500/15 text-rose-600 dark:text-rose-400': ad.status === 'down',
                'bg-muted text-muted-fg': ad.status === 'disabled',
              }"
            >
              {{
                ad.status === 'ok'
                  ? '正常'
                  : ad.status === 'warn'
                    ? '重连中'
                    : ad.status === 'down'
                      ? '异常'
                      : '未启用'
              }}
            </span>
          </div>
        </div>
      </div>

      <!-- Host & Process Resources -->
      <div class="card-elevated p-5 space-y-4">
        <div>
          <h2 class="text-sm font-semibold">主机与运行时资源</h2>
          <p class="text-xs text-muted-fg truncate">
            {{ sys?.cpu.model || 'CPU 负载与内存占用实时监控' }}
          </p>
        </div>

        <div class="space-y-3.5 pt-1">
          <div class="space-y-1.5">
            <div class="flex items-center justify-between text-xs">
              <span class="inline-flex items-center gap-1.5 text-muted-fg">
                <Cpu class="w-3.5 h-3.5 text-primary" />
                <span>CPU 负载 ({{ sys?.cpu.cores || 0 }} 核 · Load {{ sys?.cpu.loadAvg[0]?.toFixed(2) || '0.00' }})</span>
              </span>
              <span class="font-semibold tabular-nums">{{ sys?.cpu.usagePercent ?? 0 }}%</span>
            </div>
            <div class="h-2 rounded-full bg-muted overflow-hidden">
              <div
                class="h-full rounded-full bg-primary transition-all duration-300"
                :style="{ width: `${Math.min(100, sys?.cpu.usagePercent ?? 0)}%` }"
              />
            </div>
          </div>

          <div class="space-y-1.5">
            <div class="flex items-center justify-between text-xs">
              <span class="inline-flex items-center gap-1.5 text-muted-fg">
                <HardDrive class="w-3.5 h-3.5 text-primary" />
                <span>系统内存 ({{ sys ? `${formatBytes(sys.memory.used)} / ${formatBytes(sys.memory.total)}` : '--' }})</span>
              </span>
              <span class="font-semibold tabular-nums">{{ sys?.memory.usagePercent ?? 0 }}%</span>
            </div>
            <div class="h-2 rounded-full bg-muted overflow-hidden">
              <div
                class="h-full rounded-full bg-primary transition-all duration-300"
                :style="{ width: `${Math.min(100, sys?.memory.usagePercent ?? 0)}%` }"
              />
            </div>
          </div>

          <div class="grid grid-cols-3 gap-2.5 pt-2">
            <div class="p-2.5 rounded-xl bg-muted/50 border border-border/60">
              <div class="text-[11px] text-muted-fg">进程 PID</div>
              <div class="text-sm font-semibold font-mono tabular-nums mt-0.5">
                {{ sys?.runtime.pid ?? '--' }}
              </div>
            </div>
            <div class="p-2.5 rounded-xl bg-muted/50 border border-border/60">
              <div class="text-[11px] text-muted-fg">常驻内存 (RSS)</div>
              <div class="text-sm font-semibold tabular-nums mt-0.5">
                {{ sys ? formatBytes(sys.runtime.rssBytes) : '--' }}
              </div>
            </div>
            <div class="p-2.5 rounded-xl bg-muted/50 border border-border/60">
              <div class="text-[11px] text-muted-fg">Rust 引擎</div>
              <div class="text-sm font-semibold font-mono mt-0.5">
                {{ sys?.runtime.rustVersion || '2024' }}
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Active Sessions Grid -->
    <div class="card-elevated p-5 space-y-4">
      <div class="flex items-center justify-between">
        <div>
          <h2 class="text-sm font-semibold">已加载机器人实例</h2>
          <p class="text-xs text-muted-fg">点击快捷入口配置 OneBot 端口或在线调用 API</p>
        </div>
        <button
          type="button"
          class="text-xs text-primary hover:underline cursor-pointer"
          @click="router.push('/accounts')"
        >
          全部实例
        </button>
      </div>

      <div v-if="appStore.accounts.length === 0" class="py-6 text-center text-xs text-muted-fg">
        暂无实例
      </div>

      <div v-else class="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
        <div
          v-for="acc in appStore.accounts"
          :key="acc.uin"
          class="p-4 rounded-xl border border-border bg-muted/35 flex items-center justify-between gap-3"
        >
          <div class="flex items-center gap-3 min-w-0">
            <img
              :src="`/avatar/${acc.uin}`"
              :alt="acc.nickname"
              class="w-11 h-11 rounded-full border border-border shrink-0 object-cover bg-muted"
            />
            <div class="min-w-0">
              <div class="flex items-center gap-1.5">
                <span class="font-semibold text-sm truncate">{{ acc.nickname }}</span>
                <span
                  class="px-1.5 py-0.5 rounded text-[10px] font-medium"
                  :class="
                    acc.mode === 'sandbox'
                      ? 'bg-amber-500/15 text-amber-600 dark:text-amber-300'
                      : 'bg-primary/15 text-primary'
                  "
                >
                  {{ acc.mode === 'sandbox' ? '沙盒' : acc.protocol }}
                </span>
              </div>
              <div class="text-xs text-muted-fg font-mono tabular-nums">
                UIN: {{ acc.uin }}
              </div>
            </div>
          </div>

          <div class="flex items-center gap-1.5 shrink-0">
            <button
              type="button"
              class="px-2.5 py-1.5 rounded-lg text-xs bg-card border border-border hover:bg-accent transition cursor-pointer"
              @click="router.push(`/config?uin=${acc.uin}`)"
            >
              配置
            </button>
            <button
              type="button"
              class="px-2.5 py-1.5 rounded-lg text-xs bg-primary text-primary-fg hover:opacity-95 transition cursor-pointer"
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
