<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { Plus, Save, Trash2, KeyRound, RefreshCw } from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type {
  AdapterRuntimeStatus,
  HttpClientConfig,
  HttpServerConfig,
  OneBotConfig,
  WsClientConfig,
  WsServerConfig,
} from '../api/types'
import { appStore, pushToast, refreshAccountsAndConnections } from '../stores/app'

const route = useRoute()

const selectedUin = ref('')
const activeTab = ref<'general' | 'httpServers' | 'httpClients' | 'wsServers' | 'wsClients'>(
  'httpServers',
)
const saving = ref(false)
const adapterStatuses = ref<AdapterRuntimeStatus[]>([])

const cfg = ref<OneBotConfig>({
  networks: {
    httpServers: [],
    httpClients: [],
    wsServers: [],
    wsClients: [],
  },
  statusCommand: {
    enabled: true,
    swallow: false,
    cooldownSeconds: 5,
    trigger: '#sl',
  },
  historySync: {
    enabled: false,
  },
})

const tabs = computed(() => [
  { id: 'httpServers' as const, label: 'HTTP API 服务端', count: cfg.value.networks.httpServers.length },
  { id: 'wsServers' as const, label: '正向 WebSocket', count: cfg.value.networks.wsServers.length },
  { id: 'wsClients' as const, label: '反向 WebSocket', count: cfg.value.networks.wsClients.length },
  { id: 'httpClients' as const, label: 'HTTP Webhook 上报', count: cfg.value.networks.httpClients.length },
  { id: 'general' as const, label: '通用行为', count: null },
])

function randomHexToken(): string {
  const bytes = new Uint8Array(16)
  crypto.getRandomValues(bytes)
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')
}

function statusFor(kind: string, name: string): AdapterRuntimeStatus | undefined {
  return adapterStatuses.value.find((s) => s.kind === kind && s.name === name)
}

async function loadConfig(uin: string) {
  if (!uin) return
  try {
    const res = await apiFetch<{ config: OneBotConfig }>(`/api/config/${uin}`)
    cfg.value = res.config
    const conn = appStore.connections.find((c) => c.uin === uin)
    adapterStatuses.value = conn?.adapters || []
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '加载配置失败', 'error')
  }
}

async function saveAndReload() {
  if (!selectedUin.value) return
  saving.value = true
  try {
    const res = await apiFetch<{
      success: boolean
      message: string
      errors: string[]
      adapters: AdapterRuntimeStatus[]
    }>(`/api/config/${selectedUin.value}`, {
      method: 'POST',
      body: JSON.stringify(cfg.value),
    })
    adapterStatuses.value = res.adapters || []
    await refreshAccountsAndConnections()
    if (res.errors?.length) {
      pushToast(`${res.message}: ${res.errors.join('; ')}`, 'error')
    } else {
      pushToast('OneBot 节点配置已保存并热重载生效', 'success')
    }
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '保存失败', 'error')
  } finally {
    saving.value = false
  }
}

function addHttpServer() {
  const item: HttpServerConfig = {
    name: `http-${cfg.value.networks.httpServers.length + 1}`,
    enabled: true,
    host: '127.0.0.1',
    port: 3000 + cfg.value.networks.httpServers.length,
    path: '/',
    enableWebSocket: false,
    enableSse: true,
    maxPayloadBytes: 104857600,
    accessToken: randomHexToken(),
    messageFormat: 'array',
    reportSelfMessage: false,
  }
  cfg.value.networks.httpServers.push(item)
}

function addWsServer() {
  const item: WsServerConfig = {
    name: `ws-${cfg.value.networks.wsServers.length + 1}`,
    enabled: true,
    host: '127.0.0.1',
    port: 3001 + cfg.value.networks.wsServers.length,
    path: '/',
    role: 'Universal',
    maxPayloadBytes: 104857600,
    accessToken: randomHexToken(),
    messageFormat: 'array',
    reportSelfMessage: false,
  }
  cfg.value.networks.wsServers.push(item)
}

function addWsClient() {
  const item: WsClientConfig = {
    name: `ws-rev-${cfg.value.networks.wsClients.length + 1}`,
    enabled: true,
    url: 'ws://127.0.0.1:8080/onebot/v11/ws',
    role: 'Universal',
    reconnectIntervalMs: 5000,
    maxPayloadBytes: 104857600,
    accessToken: '',
    messageFormat: 'array',
    reportSelfMessage: false,
  }
  cfg.value.networks.wsClients.push(item)
}

function addHttpClient() {
  const item: HttpClientConfig = {
    name: `webhook-${cfg.value.networks.httpClients.length + 1}`,
    enabled: true,
    url: 'http://127.0.0.1:5700',
    timeoutMs: 5000,
    accessToken: '',
    messageFormat: 'array',
    reportSelfMessage: false,
  }
  cfg.value.networks.httpClients.push(item)
}

watch(selectedUin, (u) => {
  if (u) void loadConfig(u)
})

onMounted(async () => {
  if (appStore.accounts.length === 0) {
    await refreshAccountsAndConnections()
  }
  const qUin = String(route.query.uin || '')
  if (qUin && appStore.accounts.some((a) => a.uin === qUin)) {
    selectedUin.value = qUin
  } else if (appStore.accounts[0]) {
    selectedUin.value = appStore.accounts[0].uin
  }
})
</script>

<template>
  <div class="max-w-7xl mx-auto">
    <div v-if="appStore.accounts.length === 0" class="card-elevated p-12 text-center text-xs text-muted-fg">
      请先在「账号实例」中添加或扫码接入一个机器人账号后再配置网络适配器。
    </div>

    <div v-else class="grid grid-cols-1 lg:grid-cols-12 gap-5">
      <!-- Account Picker Sidebar -->
      <div class="lg:col-span-3 space-y-2">
        <div class="text-xs font-semibold text-muted-fg px-1">选择机器人账号</div>
        <button
          v-for="acc in appStore.accounts"
          :key="acc.uin"
          type="button"
          class="w-full p-3 rounded-xl border text-left flex items-center gap-3 transition cursor-pointer"
          :class="
            selectedUin === acc.uin
              ? 'bg-accent border-primary/50 shadow-xs'
              : 'bg-card border-border hover:bg-muted/60'
          "
          @click="selectedUin = acc.uin"
        >
          <img
            :src="`/avatar/${acc.uin}`"
            :alt="acc.nickname"
            class="w-9 h-9 rounded-full border border-border shrink-0"
          />
          <div class="min-w-0 flex-1">
            <div class="text-sm font-semibold truncate">{{ acc.nickname }}</div>
            <div class="text-xs font-mono text-muted-fg tabular-nums">{{ acc.uin }}</div>
          </div>
          <span
            class="w-2 h-2 rounded-full shrink-0"
            :class="acc.status === 'online' ? 'bg-emerald-500' : 'bg-muted-fg/40'"
          />
        </button>
      </div>

      <!-- Right Tabbed Adapter Editor -->
      <div class="lg:col-span-9 space-y-4">
        <div class="card-elevated p-4 flex flex-wrap items-center justify-between gap-3">
          <div class="flex flex-wrap gap-1.5">
            <button
              v-for="t in tabs"
              :key="t.id"
              type="button"
              class="px-3 py-1.5 rounded-xl text-xs font-medium transition cursor-pointer inline-flex items-center gap-1.5"
              :class="
                activeTab === t.id
                  ? 'bg-primary text-primary-fg shadow-xs'
                  : 'bg-muted/70 text-muted-fg hover:text-foreground'
              "
              @click="activeTab = t.id"
            >
              <span>{{ t.label }}</span>
              <span
                v-if="t.count !== null"
                class="px-1.5 py-0.2 rounded-full text-[10px] tabular-nums"
                :class="activeTab === t.id ? 'bg-white/20' : 'bg-card'"
              >
                {{ t.count }}
              </span>
            </button>
          </div>

          <button
            type="button"
            :disabled="saving"
            class="inline-flex items-center gap-1.5 px-4 py-2 rounded-xl text-xs font-semibold bg-primary text-primary-fg shadow-xs hover:opacity-95 active:scale-[0.98] transition cursor-pointer"
            @click="saveAndReload"
          >
            <RefreshCw v-if="saving" class="w-3.5 h-3.5 animate-spin" />
            <Save v-else class="w-3.5 h-3.5" />
            <span>{{ saving ? '热重载中...' : '保存并热重载' }}</span>
          </button>
        </div>

        <!-- Tab: HTTP Servers -->
        <div v-if="activeTab === 'httpServers'" class="space-y-3">
          <div class="flex justify-between items-center">
            <p class="text-xs text-muted-fg">
              提供 OneBot v11 HTTP REST 调用（GET/POST <code class="font-mono">/:action</code>）与可选 <code class="font-mono">/_events</code> SSE 事件流。
            </p>
            <button
              type="button"
              class="inline-flex items-center gap-1 px-3 py-1.5 rounded-xl text-xs font-medium bg-card border border-border hover:bg-accent cursor-pointer"
              @click="addHttpServer"
            >
              <Plus class="w-3.5 h-3.5 text-primary" />
              <span>新增 HTTP 服务端</span>
            </button>
          </div>

          <div
            v-for="(hs, idx) in cfg.networks.httpServers"
            :key="idx"
            class="card-elevated p-4 space-y-3"
          >
            <div class="flex items-center justify-between">
              <div class="flex items-center gap-2">
                <input
                  v-model="hs.enabled"
                  type="checkbox"
                  class="accent-primary w-4 h-4 cursor-pointer"
                />
                <input
                  v-model="hs.name"
                  type="text"
                  class="px-2 py-1 rounded-lg text-xs font-semibold bg-muted/60 border border-border"
                />
                <span
                  v-if="statusFor('httpServers', hs.name)"
                  class="text-[11px] px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-600 dark:text-emerald-300 font-mono"
                >
                  {{ statusFor('httpServers', hs.name)?.detail }}
                </span>
              </div>
              <button
                type="button"
                class="p-1.5 rounded-lg text-rose-500 hover:bg-rose-500/15 cursor-pointer"
                @click="cfg.networks.httpServers.splice(idx, 1)"
              >
                <Trash2 class="w-4 h-4" />
              </button>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-3 gap-3 text-xs">
              <label class="space-y-1">
                <span class="text-muted-fg">监听地址 (Host)</span>
                <input v-model="hs.host" type="text" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">端口 (Port)</span>
                <input v-model.number="hs.port" type="number" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono tabular-nums" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">路径前缀 (Path)</span>
                <input v-model="hs.path" type="text" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
              </label>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
              <label class="space-y-1">
                <span class="text-muted-fg flex items-center justify-between">
                  <span>Access Token</span>
                  <button
                    type="button"
                    class="text-primary hover:underline inline-flex items-center gap-0.5 cursor-pointer"
                    @click="hs.accessToken = randomHexToken()"
                  >
                    <KeyRound class="w-3 h-3" />生成随机
                  </button>
                </span>
                <input v-model="hs.accessToken" type="text" placeholder="留空表示不鉴权" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">消息上报格式</span>
                <select v-model="hs.messageFormat" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border">
                  <option value="array">消息段数组 (array)</option>
                  <option value="string">CQ 码字符串 (string)</option>
                </select>
              </label>
            </div>

            <div class="flex flex-wrap gap-4 text-xs pt-1">
              <label class="inline-flex items-center gap-1.5 cursor-pointer">
                <input v-model="hs.enableSse" type="checkbox" class="accent-primary" />
                <span>启用 <code class="font-mono">/_events</code> SSE 流</span>
              </label>
              <label class="inline-flex items-center gap-1.5 cursor-pointer">
                <input v-model="hs.enableWebSocket" type="checkbox" class="accent-primary" />
                <span>同端口升级支持 WebSocket</span>
              </label>
              <label class="inline-flex items-center gap-1.5 cursor-pointer">
                <input v-model="hs.reportSelfMessage" type="checkbox" class="accent-primary" />
                <span>上报自身发送消息 (message_sent)</span>
              </label>
            </div>
          </div>
        </div>

        <!-- Tab: Forward WS Servers -->
        <div v-if="activeTab === 'wsServers'" class="space-y-3">
          <div class="flex justify-between items-center">
            <p class="text-xs text-muted-fg">
              正向 WebSocket 服务端，Universal 模式下同时支持 <code class="font-mono">/</code>、<code class="font-mono">/api</code> 与 <code class="font-mono">/event</code> 路径。
            </p>
            <button
              type="button"
              class="inline-flex items-center gap-1 px-3 py-1.5 rounded-xl text-xs font-medium bg-card border border-border hover:bg-accent cursor-pointer"
              @click="addWsServer"
            >
              <Plus class="w-3.5 h-3.5 text-primary" />
              <span>新增正向 WS</span>
            </button>
          </div>

          <div
            v-for="(ws, idx) in cfg.networks.wsServers"
            :key="idx"
            class="card-elevated p-4 space-y-3"
          >
            <div class="flex items-center justify-between">
              <div class="flex items-center gap-2">
                <input v-model="ws.enabled" type="checkbox" class="accent-primary w-4 h-4 cursor-pointer" />
                <input v-model="ws.name" type="text" class="px-2 py-1 rounded-lg text-xs font-semibold bg-muted/60 border border-border" />
              </div>
              <button
                type="button"
                class="p-1.5 rounded-lg text-rose-500 hover:bg-rose-500/15 cursor-pointer"
                @click="cfg.networks.wsServers.splice(idx, 1)"
              >
                <Trash2 class="w-4 h-4" />
              </button>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-4 gap-3 text-xs">
              <label class="space-y-1">
                <span class="text-muted-fg">监听地址</span>
                <input v-model="ws.host" type="text" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">端口</span>
                <input v-model.number="ws.port" type="number" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono tabular-nums" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">路径</span>
                <input v-model="ws.path" type="text" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">连接角色</span>
                <select v-model="ws.role" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border">
                  <option value="Universal">Universal</option>
                  <option value="Api">API Only</option>
                  <option value="Event">Event Only</option>
                </select>
              </label>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
              <label class="space-y-1">
                <span class="text-muted-fg flex items-center justify-between">
                  <span>Access Token</span>
                  <button type="button" class="text-primary hover:underline cursor-pointer" @click="ws.accessToken = randomHexToken()">
                    生成随机
                  </button>
                </span>
                <input v-model="ws.accessToken" type="text" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">消息格式</span>
                <select v-model="ws.messageFormat" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border">
                  <option value="array">消息段数组 (array)</option>
                  <option value="string">CQ 码字符串 (string)</option>
                </select>
              </label>
            </div>
          </div>
        </div>

        <!-- Tab: Reverse WS Clients -->
        <div v-if="activeTab === 'wsClients'" class="space-y-3">
          <div class="flex justify-between items-center">
            <p class="text-xs text-muted-fg">
              主动连接至 NoneBot2 / Koishi / AstrBot 等消费端反向 WebSocket 地址，断线自动重连。
            </p>
            <button
              type="button"
              class="inline-flex items-center gap-1 px-3 py-1.5 rounded-xl text-xs font-medium bg-card border border-border hover:bg-accent cursor-pointer"
              @click="addWsClient"
            >
              <Plus class="w-3.5 h-3.5 text-primary" />
              <span>新增反向 WS</span>
            </button>
          </div>

          <div
            v-for="(wc, idx) in cfg.networks.wsClients"
            :key="idx"
            class="card-elevated p-4 space-y-3"
          >
            <div class="flex items-center justify-between">
              <div class="flex items-center gap-2">
                <input v-model="wc.enabled" type="checkbox" class="accent-primary w-4 h-4 cursor-pointer" />
                <input v-model="wc.name" type="text" class="px-2 py-1 rounded-lg text-xs font-semibold bg-muted/60 border border-border" />
              </div>
              <button
                type="button"
                class="p-1.5 rounded-lg text-rose-500 hover:bg-rose-500/15 cursor-pointer"
                @click="cfg.networks.wsClients.splice(idx, 1)"
              >
                <Trash2 class="w-4 h-4" />
              </button>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-3 gap-3 text-xs">
              <label class="sm:col-span-2 space-y-1">
                <span class="text-muted-fg">目标 WebSocket URL</span>
                <input v-model="wc.url" type="text" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">重连间隔 (ms)</span>
                <input v-model.number="wc.reconnectIntervalMs" type="number" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono tabular-nums" />
              </label>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
              <label class="space-y-1">
                <span class="text-muted-fg">Access Token</span>
                <input v-model="wc.accessToken" type="text" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">消息格式</span>
                <select v-model="wc.messageFormat" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border">
                  <option value="array">消息段数组 (array)</option>
                  <option value="string">CQ 码字符串 (string)</option>
                </select>
              </label>
            </div>
          </div>
        </div>

        <!-- Tab: HTTP Webhook Clients -->
        <div v-if="activeTab === 'httpClients'" class="space-y-3">
          <div class="flex justify-between items-center">
            <p class="text-xs text-muted-fg">
              通过 HTTP POST 推送事件（附带 <code class="font-mono">X-Signature: sha1=...</code> HMAC 签名），并支持响应体快速操作。
            </p>
            <button
              type="button"
              class="inline-flex items-center gap-1 px-3 py-1.5 rounded-xl text-xs font-medium bg-card border border-border hover:bg-accent cursor-pointer"
              @click="addHttpClient"
            >
              <Plus class="w-3.5 h-3.5 text-primary" />
              <span>新增 Webhook</span>
            </button>
          </div>

          <div
            v-for="(hc, idx) in cfg.networks.httpClients"
            :key="idx"
            class="card-elevated p-4 space-y-3"
          >
            <div class="flex items-center justify-between">
              <div class="flex items-center gap-2">
                <input v-model="hc.enabled" type="checkbox" class="accent-primary w-4 h-4 cursor-pointer" />
                <input v-model="hc.name" type="text" class="px-2 py-1 rounded-lg text-xs font-semibold bg-muted/60 border border-border" />
              </div>
              <button
                type="button"
                class="p-1.5 rounded-lg text-rose-500 hover:bg-rose-500/15 cursor-pointer"
                @click="cfg.networks.httpClients.splice(idx, 1)"
              >
                <Trash2 class="w-4 h-4" />
              </button>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-3 gap-3 text-xs">
              <label class="sm:col-span-2 space-y-1">
                <span class="text-muted-fg">上报目标 URL</span>
                <input v-model="hc.url" type="text" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">超时 (ms)</span>
                <input v-model.number="hc.timeoutMs" type="number" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono tabular-nums" />
              </label>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
              <label class="space-y-1">
                <span class="text-muted-fg">HMAC Secret (Access Token)</span>
                <input v-model="hc.accessToken" type="text" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
              </label>
              <label class="space-y-1">
                <span class="text-muted-fg">消息格式</span>
                <select v-model="hc.messageFormat" class="w-full px-2.5 py-1.5 rounded-lg bg-muted/60 border border-border">
                  <option value="array">消息段数组 (array)</option>
                  <option value="string">CQ 码字符串 (string)</option>
                </select>
              </label>
            </div>
          </div>
        </div>

        <!-- Tab: General -->
        <div v-if="activeTab === 'general'" class="card-elevated p-5 space-y-4 text-xs">
          <div class="flex items-center justify-between">
            <div>
              <div class="font-semibold text-sm">内置状态自检指令</div>
              <p class="text-muted-fg">收到匹配消息时自动回复当前机器人运行状态与消息计数</p>
            </div>
            <input v-model="cfg.statusCommand.enabled" type="checkbox" class="accent-primary w-4 h-4 cursor-pointer" />
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-2 border-t border-border/60">
            <label class="space-y-1">
              <span class="text-muted-fg">触发词</span>
              <input v-model="cfg.statusCommand.trigger" type="text" class="w-full px-3 py-1.5 rounded-lg bg-muted/60 border border-border font-mono" />
            </label>
            <label class="space-y-1">
              <span class="text-muted-fg">冷却时间 (秒)</span>
              <input v-model.number="cfg.statusCommand.cooldownSeconds" type="number" class="w-full px-3 py-1.5 rounded-lg bg-muted/60 border border-border font-mono tabular-nums" />
            </label>
          </div>

          <label class="inline-flex items-center gap-2 cursor-pointer">
            <input v-model="cfg.statusCommand.swallow" type="checkbox" class="accent-primary" />
            <span>命中状态指令后拦截该消息，不再继续向消费端上报</span>
          </label>
        </div>
      </div>
    </div>
  </div>
</template>
