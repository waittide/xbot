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
  { id: 'httpServers' as const, label: 'HTTP 服务端', count: cfg.value.networks.httpServers.length },
  { id: 'wsServers' as const, label: '正向 WebSocket', count: cfg.value.networks.wsServers.length },
  { id: 'wsClients' as const, label: '反向 WebSocket', count: cfg.value.networks.wsClients.length },
  { id: 'httpClients' as const, label: 'HTTP Webhook', count: cfg.value.networks.httpClients.length },
  { id: 'general' as const, label: '通用策略', count: null },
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
    <div
      v-if="appStore.accounts.length === 0"
      class="md-card-outlined p-14 text-center md-body-medium text-md-on-surface-variant"
    >
      请先在「账号实例」中添加或扫码接入一个机器人账号后再配置 OneBot 网络适配器。
    </div>

    <div v-else class="grid grid-cols-1 lg:grid-cols-12 gap-5">
      <!-- Left MD3 Navigation List for Accounts -->
      <div class="lg:col-span-3 space-y-2">
        <div class="md-label-medium text-md-on-surface-variant px-3 py-1">
          选择机器人账号
        </div>
        <button
          v-for="acc in appStore.accounts"
          :key="acc.uin"
          type="button"
          class="w-full px-4 py-3 rounded-full flex items-center gap-3 text-left transition cursor-pointer"
          :class="
            selectedUin === acc.uin
              ? 'bg-md-secondary-container text-md-on-secondary-container'
              : 'hover:bg-md-on-surface/6 text-md-on-surface'
          "
          @click="selectedUin = acc.uin"
        >
          <img
            :src="`/avatar/${acc.uin}`"
            :alt="acc.nickname"
            class="w-9 h-9 rounded-full border border-md-outline-variant shrink-0"
          />
          <div class="min-w-0 flex-1">
            <div class="md-title-small truncate">{{ acc.nickname }}</div>
            <div class="md-body-small opacity-80 font-mono tabular-nums">
              {{ acc.uin }}
            </div>
          </div>
          <span
            class="w-2.5 h-2.5 rounded-full shrink-0"
            :class="acc.status === 'online' ? 'bg-emerald-500' : 'bg-md-outline'"
          />
        </button>
      </div>

      <!-- Right MD3 Primary Tabs + Adapter Cards -->
      <div class="lg:col-span-9 space-y-5">
        <div class="md-card-outlined overflow-hidden">
          <div class="flex flex-wrap items-center justify-between gap-3 px-4 pt-2">
            <div class="md-tabs-bar !border-b-0">
              <button
                v-for="t in tabs"
                :key="t.id"
                type="button"
                class="md-tab-btn"
                :class="activeTab === t.id ? 'md-tab-btn-active' : ''"
                @click="activeTab = t.id"
              >
                <span>{{ t.label }}</span>
                <span
                  v-if="t.count !== null"
                  class="px-2 py-0.5 rounded-full md-label-small tabular-nums"
                  :class="
                    activeTab === t.id
                      ? 'bg-md-primary-container text-md-on-primary-container'
                      : 'bg-md-surface-container-high text-md-on-surface-variant'
                  "
                >
                  {{ t.count }}
                </span>
              </button>
            </div>

            <button
              type="button"
              :disabled="saving"
              class="md-btn-filled my-2"
              @click="saveAndReload"
            >
              <RefreshCw v-if="saving" class="w-4 h-4 animate-spin" />
              <Save v-else class="w-4 h-4" />
              <span>{{ saving ? '热重载中...' : '保存并热重载' }}</span>
            </button>
          </div>
          <div class="border-t border-md-outline-variant" />
        </div>

        <!-- Tab: HTTP Servers -->
        <div v-if="activeTab === 'httpServers'" class="space-y-4">
          <div class="flex flex-wrap justify-between items-center gap-2">
            <p class="md-body-small text-md-on-surface-variant">
              提供 OneBot v11 HTTP REST 调用（GET/POST <code class="font-mono">/:action</code>）与可选
              <code class="font-mono">/_events</code> SSE 事件流。
            </p>
            <button type="button" class="md-btn-tonal !h-9" @click="addHttpServer">
              <Plus class="w-4 h-4" />
              <span>新增 HTTP 服务端</span>
            </button>
          </div>

          <div
            v-for="(hs, idx) in cfg.networks.httpServers"
            :key="idx"
            class="md-card-elevated p-5 space-y-4"
          >
            <div class="flex items-center justify-between gap-3">
              <div class="flex items-center gap-3">
                <input v-model="hs.enabled" type="checkbox" class="md-switch" />
                <input
                  v-model="hs.name"
                  type="text"
                  class="md-input !w-40 !py-1.5 font-medium"
                />
                <span
                  v-if="statusFor('httpServers', hs.name)"
                  class="px-3 py-1 rounded-full md-label-small font-mono bg-md-primary-container text-md-on-primary-container"
                >
                  {{ statusFor('httpServers', hs.name)?.detail }}
                </span>
              </div>
              <button
                type="button"
                class="md-icon-btn hover:!text-md-error"
                @click="cfg.networks.httpServers.splice(idx, 1)"
              >
                <Trash2 class="w-4.5 h-4.5" />
              </button>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-3 gap-3.5">
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">监听地址 (Host)</span>
                <input v-model="hs.host" type="text" class="md-input font-mono" />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">端口 (Port)</span>
                <input v-model.number="hs.port" type="number" class="md-input font-mono tabular-nums" />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">路径前缀 (Path)</span>
                <input v-model="hs.path" type="text" class="md-input font-mono" />
              </label>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant flex items-center justify-between">
                  <span>Access Token</span>
                  <button
                    type="button"
                    class="text-md-primary hover:underline inline-flex items-center gap-1 cursor-pointer"
                    @click="hs.accessToken = randomHexToken()"
                  >
                    <KeyRound class="w-3.5 h-3.5" />生成随机
                  </button>
                </span>
                <input
                  v-model="hs.accessToken"
                  type="text"
                  placeholder="留空表示不鉴权"
                  class="md-input font-mono"
                />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">消息上报格式</span>
                <select v-model="hs.messageFormat" class="md-select">
                  <option value="array">消息段数组 (array)</option>
                  <option value="string">CQ 码字符串 (string)</option>
                </select>
              </label>
            </div>

            <div class="flex flex-wrap gap-6 pt-2 border-t border-md-outline-variant/60 md-body-small">
              <label class="inline-flex items-center gap-2.5 cursor-pointer">
                <input v-model="hs.enableSse" type="checkbox" class="md-switch" />
                <span>启用 <code class="font-mono">/_events</code> SSE 流</span>
              </label>
              <label class="inline-flex items-center gap-2.5 cursor-pointer">
                <input v-model="hs.enableWebSocket" type="checkbox" class="md-switch" />
                <span>同端口升级 WebSocket</span>
              </label>
              <label class="inline-flex items-center gap-2.5 cursor-pointer">
                <input v-model="hs.reportSelfMessage" type="checkbox" class="md-switch" />
                <span>上报自身消息 (message_sent)</span>
              </label>
            </div>
          </div>
        </div>

        <!-- Tab: Forward WS Servers -->
        <div v-if="activeTab === 'wsServers'" class="space-y-4">
          <div class="flex flex-wrap justify-between items-center gap-2">
            <p class="md-body-small text-md-on-surface-variant">
              正向 WebSocket 服务端，Universal 角色下同时兼容 <code class="font-mono">/</code>、<code class="font-mono">/api</code> 与 <code class="font-mono">/event</code>。
            </p>
            <button type="button" class="md-btn-tonal !h-9" @click="addWsServer">
              <Plus class="w-4 h-4" />
              <span>新增正向 WS</span>
            </button>
          </div>

          <div
            v-for="(ws, idx) in cfg.networks.wsServers"
            :key="idx"
            class="md-card-elevated p-5 space-y-4"
          >
            <div class="flex items-center justify-between gap-3">
              <div class="flex items-center gap-3">
                <input v-model="ws.enabled" type="checkbox" class="md-switch" />
                <input v-model="ws.name" type="text" class="md-input !w-40 !py-1.5 font-medium" />
              </div>
              <button
                type="button"
                class="md-icon-btn hover:!text-md-error"
                @click="cfg.networks.wsServers.splice(idx, 1)"
              >
                <Trash2 class="w-4.5 h-4.5" />
              </button>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-4 gap-3.5">
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">监听地址</span>
                <input v-model="ws.host" type="text" class="md-input font-mono" />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">端口</span>
                <input v-model.number="ws.port" type="number" class="md-input font-mono tabular-nums" />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">路径</span>
                <input v-model="ws.path" type="text" class="md-input font-mono" />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">连接角色</span>
                <select v-model="ws.role" class="md-select">
                  <option value="Universal">Universal</option>
                  <option value="Api">API Only</option>
                  <option value="Event">Event Only</option>
                </select>
              </label>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant flex items-center justify-between">
                  <span>Access Token</span>
                  <button
                    type="button"
                    class="text-md-primary hover:underline cursor-pointer"
                    @click="ws.accessToken = randomHexToken()"
                  >
                    生成随机
                  </button>
                </span>
                <input v-model="ws.accessToken" type="text" class="md-input font-mono" />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">消息格式</span>
                <select v-model="ws.messageFormat" class="md-select">
                  <option value="array">消息段数组 (array)</option>
                  <option value="string">CQ 码字符串 (string)</option>
                </select>
              </label>
            </div>
          </div>
        </div>

        <!-- Tab: Reverse WS Clients -->
        <div v-if="activeTab === 'wsClients'" class="space-y-4">
          <div class="flex flex-wrap justify-between items-center gap-2">
            <p class="md-body-small text-md-on-surface-variant">
              主动连接至 NoneBot2 / Koishi / AstrBot 等反向 WebSocket 地址，内置定时 Ping 保活与断线自动重连。
            </p>
            <button type="button" class="md-btn-tonal !h-9" @click="addWsClient">
              <Plus class="w-4 h-4" />
              <span>新增反向 WS</span>
            </button>
          </div>

          <div
            v-for="(wc, idx) in cfg.networks.wsClients"
            :key="idx"
            class="md-card-elevated p-5 space-y-4"
          >
            <div class="flex items-center justify-between gap-3">
              <div class="flex items-center gap-3">
                <input v-model="wc.enabled" type="checkbox" class="md-switch" />
                <input v-model="wc.name" type="text" class="md-input !w-40 !py-1.5 font-medium" />
              </div>
              <button
                type="button"
                class="md-icon-btn hover:!text-md-error"
                @click="cfg.networks.wsClients.splice(idx, 1)"
              >
                <Trash2 class="w-4.5 h-4.5" />
              </button>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-3 gap-3.5">
              <label class="sm:col-span-2 space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">目标 WebSocket URL</span>
                <input v-model="wc.url" type="text" class="md-input font-mono" />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">重连间隔 (ms)</span>
                <input v-model.number="wc.reconnectIntervalMs" type="number" class="md-input font-mono tabular-nums" />
              </label>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">Access Token</span>
                <input v-model="wc.accessToken" type="text" class="md-input font-mono" />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">消息格式</span>
                <select v-model="wc.messageFormat" class="md-select">
                  <option value="array">消息段数组 (array)</option>
                  <option value="string">CQ 码字符串 (string)</option>
                </select>
              </label>
            </div>
          </div>
        </div>

        <!-- Tab: HTTP Webhook Clients -->
        <div v-if="activeTab === 'httpClients'" class="space-y-4">
          <div class="flex flex-wrap justify-between items-center gap-2">
            <p class="md-body-small text-md-on-surface-variant">
              通过 HTTP POST 推送事件（附带 <code class="font-mono">X-Signature: sha1=...</code> HMAC 签名），并支持响应 JSON 快速操作。
            </p>
            <button type="button" class="md-btn-tonal !h-9" @click="addHttpClient">
              <Plus class="w-4 h-4" />
              <span>新增 Webhook</span>
            </button>
          </div>

          <div
            v-for="(hc, idx) in cfg.networks.httpClients"
            :key="idx"
            class="md-card-elevated p-5 space-y-4"
          >
            <div class="flex items-center justify-between gap-3">
              <div class="flex items-center gap-3">
                <input v-model="hc.enabled" type="checkbox" class="md-switch" />
                <input v-model="hc.name" type="text" class="md-input !w-40 !py-1.5 font-medium" />
              </div>
              <button
                type="button"
                class="md-icon-btn hover:!text-md-error"
                @click="cfg.networks.httpClients.splice(idx, 1)"
              >
                <Trash2 class="w-4.5 h-4.5" />
              </button>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-3 gap-3.5">
              <label class="sm:col-span-2 space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">上报目标 URL</span>
                <input v-model="hc.url" type="text" class="md-input font-mono" />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">超时时间 (ms)</span>
                <input v-model.number="hc.timeoutMs" type="number" class="md-input font-mono tabular-nums" />
              </label>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">HMAC Secret (Access Token)</span>
                <input v-model="hc.accessToken" type="text" class="md-input font-mono" />
              </label>
              <label class="space-y-1">
                <span class="md-label-medium text-md-on-surface-variant">消息格式</span>
                <select v-model="hc.messageFormat" class="md-select">
                  <option value="array">消息段数组 (array)</option>
                  <option value="string">CQ 码字符串 (string)</option>
                </select>
              </label>
            </div>
          </div>
        </div>

        <!-- Tab: General -->
        <div v-if="activeTab === 'general'" class="md-card-elevated p-6 space-y-5">
          <div class="flex items-center justify-between gap-4">
            <div>
              <div class="md-title-medium">内置状态自检指令</div>
              <p class="md-body-small text-md-on-surface-variant mt-0.5">
                收到匹配触发词时自动回复当前机器人在线状态、运行时长与 SQLite 消息统计
              </p>
            </div>
            <input v-model="cfg.statusCommand.enabled" type="checkbox" class="md-switch" />
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-4 pt-3 border-t border-md-outline-variant/60">
            <label class="space-y-1">
              <span class="md-label-medium text-md-on-surface-variant">触发指令词</span>
              <input v-model="cfg.statusCommand.trigger" type="text" class="md-input font-mono" />
            </label>
            <label class="space-y-1">
              <span class="md-label-medium text-md-on-surface-variant">触发冷却时间 (秒)</span>
              <input v-model.number="cfg.statusCommand.cooldownSeconds" type="number" class="md-input font-mono tabular-nums" />
            </label>
          </div>

          <label class="flex items-center justify-between gap-4 pt-2 cursor-pointer">
            <span class="md-body-medium">命中状态自检指令后拦截广播，不再向消费端推送该条消息</span>
            <input v-model="cfg.statusCommand.swallow" type="checkbox" class="md-switch" />
          </label>
        </div>
      </div>
    </div>
  </div>
</template>
