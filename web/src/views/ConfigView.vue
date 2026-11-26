<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import {
  Globe,
  PlugZap,
  Plus,
  Radio,
  RefreshCw,
  Save,
  Sliders,
  Trash2,
  Webhook,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { AdapterRuntimeStatus, OneBotConfig } from '../api/types'
import {
  appStore,
  pushToast,
  refreshAccountsAndConnections,
} from '../stores/app'

const route = useRoute()

const selectedBotId = ref<string>('')
const activeTab = ref<'httpServers' | 'httpClients' | 'wsServers' | 'wsClients' | 'general'>('httpServers')
const config = ref<OneBotConfig | null>(null)
const loading = ref(false)
const saving = ref(false)

const currentAdapters = computed<AdapterRuntimeStatus[]>(() => {
  const conn = appStore.connections.find((c) => c.botId === selectedBotId.value)
  return conn?.adapters || []
})

function adapterStatusClass(status: string): string {
  switch (status) {
    case 'ok':
      return 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
    case 'warn':
      return 'bg-amber-500/20 text-amber-800 dark:text-amber-200'
    case 'disabled':
      return 'bg-md-surface-container-highest text-md-on-surface-variant'
    case 'down':
    default:
      return 'bg-md-error-container text-md-on-error-container'
  }
}

async function loadConfig(botId: string) {
  if (!botId) {
    config.value = null
    return
  }
  loading.value = true
  try {
    const res = await apiFetch<{ config: OneBotConfig }>(`/api/config/${botId}`)
    config.value = res.config
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '读取 OneBot 配置失败', 'error')
  } finally {
    loading.value = false
  }
}

watch(selectedBotId, (id) => {
  if (id) void loadConfig(id)
})

async function saveConfig() {
  if (!selectedBotId.value || !config.value) return
  saving.value = true
  try {
    const res = await apiFetch<{
      success?: boolean
      message?: string
      errors?: string[]
      config?: OneBotConfig
    }>(`/api/config/${selectedBotId.value}`, {
      method: 'POST',
      body: JSON.stringify(config.value),
    })
    if (res.config) {
      config.value = res.config
    }
    await refreshAccountsAndConnections()
    if (res.errors && res.errors.length > 0) {
      pushToast(`部分节点启动失败：${res.errors.join('; ')}`, 'error')
    } else {
      pushToast(res.message || 'OneBot 网关配置已保存并热重载生效', 'success')
    }
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '保存配置失败', 'error')
  } finally {
    saving.value = false
  }
}

function addHttpServer() {
  if (!config.value) return
  const idx = config.value.networks.httpServers.length + 1
  config.value.networks.httpServers.push({
    name: `http-server-${idx}`,
    enabled: true,
    host: '127.0.0.1',
    port: 5700 + idx - 1,
    path: '/',
    enableWebSocket: true,
    enableSse: true,
    maxPayloadBytes: 16 * 1024 * 1024,
    accessToken: '',
    messageFormat: 'array',
    reportSelfMessage: false,
  })
}

function addHttpClient() {
  if (!config.value) return
  const idx = config.value.networks.httpClients.length + 1
  config.value.networks.httpClients.push({
    name: `webhook-${idx}`,
    enabled: true,
    url: 'http://127.0.0.1:8080/onebot/v11/webhook',
    timeoutMs: 8000,
    accessToken: '',
    messageFormat: 'array',
    reportSelfMessage: false,
  })
}

function addWsServer() {
  if (!config.value) return
  const idx = config.value.networks.wsServers.length + 1
  config.value.networks.wsServers.push({
    name: `ws-server-${idx}`,
    enabled: true,
    host: '127.0.0.1',
    port: 6700 + idx - 1,
    path: '/',
    role: 'Universal',
    maxPayloadBytes: 16 * 1024 * 1024,
    accessToken: '',
    messageFormat: 'array',
    reportSelfMessage: false,
  })
}

function addWsClient() {
  if (!config.value) return
  const idx = config.value.networks.wsClients.length + 1
  config.value.networks.wsClients.push({
    name: `ws-reverse-${idx}`,
    enabled: true,
    url: 'ws://127.0.0.1:8080/onebot/v11/ws',
    role: 'Universal',
    reconnectIntervalMs: 3000,
    maxPayloadBytes: 16 * 1024 * 1024,
    accessToken: '',
    messageFormat: 'array',
    reportSelfMessage: false,
  })
}

onMounted(async () => {
  await refreshAccountsAndConnections()
  const queryId = typeof route.query.botId === 'string' ? route.query.botId : ''
  if (queryId && appStore.accounts.some((a) => a.botId === queryId)) {
    selectedBotId.value = queryId
  } else if (appStore.accounts[0]) {
    selectedBotId.value = appStore.accounts[0].botId
  }
})
</script>

<template>
  <div class="space-y-5">
    <!-- Top Instance Selector & Save Bar -->
    <div
      class="md-card-elevated p-4 flex flex-col sm:flex-row sm:items-center justify-between gap-3"
    >
      <div class="flex flex-wrap items-center gap-3">
        <span class="md-label-large text-md-on-surface-variant">目标机器人实例</span>
        <select
          v-model="selectedBotId"
          class="md-select !w-auto min-w-60 font-mono"
          :disabled="appStore.accounts.length === 0"
        >
          <option v-if="appStore.accounts.length === 0" value="">
            暂无实例，请先前往「机器人实例」创建
          </option>
          <option
            v-for="acc in appStore.accounts"
            :key="acc.botId"
            :value="acc.botId"
          >
            {{ acc.nickname }} (#{{ acc.botId }} · {{ acc.protocol }})
          </option>
        </select>
      </div>

      <div class="flex items-center gap-2">
        <button
          type="button"
          class="md-icon-btn"
          title="重新加载"
          :disabled="!selectedBotId || loading"
          @click="loadConfig(selectedBotId)"
        >
          <RefreshCw class="w-4 h-4" :class="loading ? 'animate-spin' : ''" />
        </button>
        <button
          type="button"
          class="md-btn-filled"
          :disabled="!selectedBotId || !config || saving"
          @click="saveConfig"
        >
          <Save class="w-4 h-4" />
          <span>{{ saving ? '热重载中...' : '保存并热重载' }}</span>
        </button>
      </div>
    </div>

    <div
      v-if="!config"
      class="md-card-tonal p-10 text-center md-body-medium text-md-on-surface-variant"
    >
      请先创建一个机器人实例以配置其专属 OneBot v11 北向网络节点。
    </div>

    <template v-else>
      <!-- MD3 Primary Tabs -->
      <div class="md-tabs-bar">
        <button
          type="button"
          class="md-tab-btn"
          :class="activeTab === 'httpServers' ? 'md-tab-btn-active' : ''"
          @click="activeTab = 'httpServers'"
        >
          <Globe class="w-4 h-4" />
          <span>HTTP 服务端 ({{ config.networks.httpServers.length }})</span>
        </button>
        <button
          type="button"
          class="md-tab-btn"
          :class="activeTab === 'httpClients' ? 'md-tab-btn-active' : ''"
          @click="activeTab = 'httpClients'"
        >
          <Webhook class="w-4 h-4" />
          <span>HTTP Webhook ({{ config.networks.httpClients.length }})</span>
        </button>
        <button
          type="button"
          class="md-tab-btn"
          :class="activeTab === 'wsServers' ? 'md-tab-btn-active' : ''"
          @click="activeTab = 'wsServers'"
        >
          <Radio class="w-4 h-4" />
          <span>正向 WebSocket ({{ config.networks.wsServers.length }})</span>
        </button>
        <button
          type="button"
          class="md-tab-btn"
          :class="activeTab === 'wsClients' ? 'md-tab-btn-active' : ''"
          @click="activeTab = 'wsClients'"
        >
          <PlugZap class="w-4 h-4" />
          <span>反向 WebSocket ({{ config.networks.wsClients.length }})</span>
        </button>
        <button
          type="button"
          class="md-tab-btn"
          :class="activeTab === 'general' ? 'md-tab-btn-active' : ''"
          @click="activeTab = 'general'"
        >
          <Sliders class="w-4 h-4" />
          <span>通用策略与状态</span>
        </button>
      </div>

      <!-- Tab 1: HTTP Servers -->
      <div v-if="activeTab === 'httpServers'" class="space-y-4">
        <div class="flex items-center justify-between">
          <p class="md-body-small text-md-on-surface-variant">
            提供标准 OneBot v11 HTTP REST 调用、<code class="font-mono">/_events</code> SSE 事件流以及同端口 WebSocket 升级。
          </p>
          <button type="button" class="md-btn-tonal" @click="addHttpServer">
            <Plus class="w-4 h-4" />
            <span>新增 HTTP 服务端</span>
          </button>
        </div>

        <div
          v-for="(srv, idx) in config.networks.httpServers"
          :key="idx"
          class="md-card-outlined p-5 space-y-4"
        >
          <div class="flex items-center justify-between gap-3">
            <div class="flex items-center gap-3">
              <input v-model="srv.enabled" type="checkbox" class="md-switch" />
              <input
                v-model="srv.name"
                type="text"
                class="md-input !w-48 font-mono !py-1.5"
              />
            </div>
            <button
              type="button"
              class="md-btn-error-tonal"
              @click="config.networks.httpServers.splice(idx, 1)"
            >
              <Trash2 class="w-3.5 h-3.5" />
              <span>删除</span>
            </button>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">监听地址 Host</label>
              <input v-model="srv.host" type="text" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">监听端口 Port</label>
              <input v-model.number="srv.port" type="number" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">挂载路径 Path</label>
              <input v-model="srv.path" type="text" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">消息格式</label>
              <select v-model="srv.messageFormat" class="md-select">
                <option value="array">array (消息段数组)</option>
                <option value="string">string (CQ 码字符串)</option>
              </select>
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">最大负载字节</label>
              <input
                v-model.number="srv.maxPayloadBytes"
                type="number"
                min="1024"
                class="md-input font-mono"
              />
            </div>
            <div class="space-y-1 sm:col-span-3">
              <label class="md-label-medium text-md-on-surface-variant">Access Token（可选）</label>
              <input
                v-model="srv.accessToken"
                type="password"
                placeholder="留空则不校验 Bearer / access_token"
                class="md-input font-mono"
              />
            </div>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <label class="flex items-center justify-between gap-2 p-2.5 rounded-xl bg-md-surface-container">
              <span class="md-body-small">启用 /_events SSE</span>
              <input v-model="srv.enableSse" type="checkbox" class="md-switch" />
            </label>
            <label class="flex items-center justify-between gap-2 p-2.5 rounded-xl bg-md-surface-container">
              <span class="md-body-small">同端口 WS 升级</span>
              <input v-model="srv.enableWebSocket" type="checkbox" class="md-switch" />
            </label>
            <label class="flex items-center justify-between gap-2 p-2.5 rounded-xl bg-md-surface-container">
              <span class="md-body-small">上报自身消息</span>
              <input v-model="srv.reportSelfMessage" type="checkbox" class="md-switch" />
            </label>
          </div>
        </div>
      </div>

      <!-- Tab 2: HTTP Webhook Clients -->
      <div v-else-if="activeTab === 'httpClients'" class="space-y-4">
        <div class="flex items-center justify-between">
          <p class="md-body-small text-md-on-surface-variant">
            主动向外部业务后端推送事件，支持 <code class="font-mono">X-Signature</code> HMAC-SHA1 签名与快速操作响应（Quick-Operation）。
          </p>
          <button type="button" class="md-btn-tonal" @click="addHttpClient">
            <Plus class="w-4 h-4" />
            <span>新增 Webhook 节点</span>
          </button>
        </div>

        <div
          v-for="(cli, idx) in config.networks.httpClients"
          :key="idx"
          class="md-card-outlined p-5 space-y-4"
        >
          <div class="flex items-center justify-between gap-3">
            <div class="flex items-center gap-3">
              <input v-model="cli.enabled" type="checkbox" class="md-switch" />
              <input v-model="cli.name" type="text" class="md-input !w-48 font-mono !py-1.5" />
            </div>
            <button
              type="button"
              class="md-btn-error-tonal"
              @click="config.networks.httpClients.splice(idx, 1)"
            >
              <Trash2 class="w-3.5 h-3.5" />
              <span>删除</span>
            </button>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
            <div class="space-y-1 sm:col-span-2">
              <label class="md-label-medium text-md-on-surface-variant">目标 Webhook URL</label>
              <input v-model="cli.url" type="text" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">超时 (ms)</label>
              <input v-model.number="cli.timeoutMs" type="number" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">消息格式</label>
              <select v-model="cli.messageFormat" class="md-select">
                <option value="array">array</option>
                <option value="string">string</option>
              </select>
            </div>
            <div class="space-y-1 sm:col-span-3">
              <label class="md-label-medium text-md-on-surface-variant">Secret / Access Token（用于 HMAC-SHA1）</label>
              <input v-model="cli.accessToken" type="password" class="md-input font-mono" />
            </div>
            <label class="flex items-center justify-between gap-2 p-2.5 rounded-xl bg-md-surface-container">
              <span class="md-body-small">上报自身消息</span>
              <input v-model="cli.reportSelfMessage" type="checkbox" class="md-switch" />
            </label>
          </div>
        </div>
      </div>

      <!-- Tab 3: Forward WS Servers -->
      <div v-else-if="activeTab === 'wsServers'" class="space-y-4">
        <div class="flex items-center justify-between">
          <p class="md-body-small text-md-on-surface-variant">
            正向 WebSocket 服务端，支持根目录 Universal 双工、独立 <code class="font-mono">/api</code> 与 <code class="font-mono">/event</code> 子路径。
          </p>
          <button type="button" class="md-btn-tonal" @click="addWsServer">
            <Plus class="w-4 h-4" />
            <span>新增正向 WS</span>
          </button>
        </div>

        <div
          v-for="(ws, idx) in config.networks.wsServers"
          :key="idx"
          class="md-card-outlined p-5 space-y-4"
        >
          <div class="flex items-center justify-between gap-3">
            <div class="flex items-center gap-3">
              <input v-model="ws.enabled" type="checkbox" class="md-switch" />
              <input v-model="ws.name" type="text" class="md-input !w-48 font-mono !py-1.5" />
            </div>
            <button
              type="button"
              class="md-btn-error-tonal"
              @click="config.networks.wsServers.splice(idx, 1)"
            >
              <Trash2 class="w-3.5 h-3.5" />
              <span>删除</span>
            </button>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">Host</label>
              <input v-model="ws.host" type="text" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">Port</label>
              <input v-model.number="ws.port" type="number" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">挂载路径 Path</label>
              <input v-model="ws.path" type="text" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">角色 Role</label>
              <select v-model="ws.role" class="md-select">
                <option value="Universal">Universal (双向)</option>
                <option value="Api">Api (仅动作)</option>
                <option value="Event">Event (仅事件)</option>
              </select>
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">消息格式</label>
              <select v-model="ws.messageFormat" class="md-select">
                <option value="array">array</option>
                <option value="string">string</option>
              </select>
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">最大负载字节</label>
              <input
                v-model.number="ws.maxPayloadBytes"
                type="number"
                min="1024"
                class="md-input font-mono"
              />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">Access Token</label>
              <input v-model="ws.accessToken" type="password" class="md-input font-mono" />
            </div>
            <label class="flex items-center justify-between gap-2 p-2.5 rounded-xl bg-md-surface-container">
              <span class="md-body-small">上报自身消息</span>
              <input v-model="ws.reportSelfMessage" type="checkbox" class="md-switch" />
            </label>
          </div>
        </div>
      </div>

      <!-- Tab 4: Reverse WS Clients -->
      <div v-else-if="activeTab === 'wsClients'" class="space-y-4">
        <div class="flex items-center justify-between">
          <p class="md-body-small text-md-on-surface-variant">
            反向 WebSocket 客户端（兼容 NoneBot2 / Koishi / Yunzai 等框架），断线后自动重连并携带 <code class="font-mono">X-Self-ID</code>。
          </p>
          <button type="button" class="md-btn-tonal" @click="addWsClient">
            <Plus class="w-4 h-4" />
            <span>新增反向 WS</span>
          </button>
        </div>

        <div
          v-for="(wsc, idx) in config.networks.wsClients"
          :key="idx"
          class="md-card-outlined p-5 space-y-4"
        >
          <div class="flex items-center justify-between gap-3">
            <div class="flex items-center gap-3">
              <input v-model="wsc.enabled" type="checkbox" class="md-switch" />
              <input v-model="wsc.name" type="text" class="md-input !w-48 font-mono !py-1.5" />
            </div>
            <button
              type="button"
              class="md-btn-error-tonal"
              @click="config.networks.wsClients.splice(idx, 1)"
            >
              <Trash2 class="w-3.5 h-3.5" />
              <span>删除</span>
            </button>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
            <div class="space-y-1 sm:col-span-2">
              <label class="md-label-medium text-md-on-surface-variant">远端框架 WS URL</label>
              <input v-model="wsc.url" type="text" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">重连间隔 (ms)</label>
              <input v-model.number="wsc.reconnectIntervalMs" type="number" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">角色 Role</label>
              <select v-model="wsc.role" class="md-select">
                <option value="Universal">Universal</option>
                <option value="Api">Api</option>
                <option value="Event">Event</option>
              </select>
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">消息格式</label>
              <select v-model="wsc.messageFormat" class="md-select">
                <option value="array">array</option>
                <option value="string">string</option>
              </select>
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">最大负载字节</label>
              <input
                v-model.number="wsc.maxPayloadBytes"
                type="number"
                min="1024"
                class="md-input font-mono"
              />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">Access Token</label>
              <input v-model="wsc.accessToken" type="password" class="md-input font-mono" />
            </div>
            <label class="flex items-center justify-between gap-2 p-2.5 rounded-xl bg-md-surface-container">
              <span class="md-body-small">上报自身消息</span>
              <input v-model="wsc.reportSelfMessage" type="checkbox" class="md-switch" />
            </label>
          </div>
        </div>
      </div>

      <!-- Tab 5: General & Runtime Adapter Status -->
      <div v-else class="grid grid-cols-1 lg:grid-cols-2 gap-5">
        <div class="md-card-outlined p-5 space-y-4">
          <h3 class="md-title-medium">内置状态自检指令与消息持久化</h3>

          <label class="flex items-center justify-between gap-3 p-3.5 rounded-2xl bg-md-surface-container">
            <div>
              <div class="md-title-small">启用状态触发指令</div>
              <div class="md-body-small text-md-on-surface-variant">
                收到触发词时自动回复网关运行状态
              </div>
            </div>
            <input v-model="config.statusCommand.enabled" type="checkbox" class="md-switch" />
          </label>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">指令触发词</label>
              <input v-model="config.statusCommand.trigger" type="text" class="md-input font-mono" />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">冷却时间 (秒)</label>
              <input
                v-model.number="config.statusCommand.cooldownSeconds"
                type="number"
                class="md-input font-mono"
              />
            </div>
          </div>

          <label class="flex items-center justify-between gap-3 p-3.5 rounded-2xl bg-md-surface-container">
            <div>
              <div class="md-title-small">拦截状态指令（不继续下发给下游插件）</div>
              <div class="md-body-small text-md-on-surface-variant">
                避免触发词重复触发下游业务框架逻辑
              </div>
            </div>
            <input v-model="config.statusCommand.swallow" type="checkbox" class="md-switch" />
          </label>

          <label class="flex items-center justify-between gap-3 p-3.5 rounded-2xl bg-md-surface-container">
            <div>
              <div class="md-title-small">启用运行时 SQLite 消息与媒体持久化</div>
              <div class="md-body-small text-md-on-surface-variant">
                控制网关运行时是否将收发消息与媒体索引写入 SQLite（支撑 <code class="font-mono">get_msg</code> 与历史消息查询；关闭后跳过落盘）
              </div>
            </div>
            <input v-model="config.historySync.enabled" type="checkbox" class="md-switch" />
          </label>
        </div>

        <div class="md-card-outlined p-5 space-y-4">
          <h3 class="md-title-medium">当前实例适配器实时状态</h3>
          <div
            v-if="currentAdapters.length === 0"
            class="py-8 text-center md-body-small text-md-on-surface-variant"
          >
            当前实例尚未启用任何网络适配器，添加节点并点击右上角「保存并热重载」即可生效。
          </div>
          <div v-else class="space-y-2.5">
            <div
              v-for="ad in currentAdapters"
              :key="`${ad.kind}-${ad.name}`"
              class="p-3.5 rounded-2xl bg-md-surface-container-low flex items-start justify-between gap-3"
            >
              <div class="min-w-0 space-y-0.5">
                <div class="md-title-small font-mono truncate">{{ ad.name }}</div>
                <div class="md-body-small text-md-on-surface-variant truncate">
                  {{ ad.kind }} · {{ ad.detail }}
                </div>
                <div
                  v-if="ad.lastError"
                  class="md-body-small text-md-error break-words"
                >
                  {{ ad.lastError }}
                </div>
              </div>
              <span
                class="px-2.5 py-0.5 rounded-full md-label-small font-mono shrink-0"
                :class="adapterStatusClass(ad.status)"
              >
                {{ ad.status }}
              </span>
            </div>
          </div>
        </div>
      </div>
    </template>
  </div>
</template>
