<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import {
  ChevronDown,
  ChevronUp,
  Plus,
  RefreshCw,
  Save,
  Trash2,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { AdapterRuntimeStatus, OneBotConfig } from '../api/types'
import {
  appStore,
  ensureAccountsLoaded,
  pushToast,
  refreshAccountsAndConnections,
} from '../stores/app'
import { adapterBadgeClass, formatBotOptionLabel } from '../utils/format'

type ConfigTab = 'httpServers' | 'httpClients' | 'wsServers' | 'wsClients' | 'general'

const route = useRoute()

const selectedBotId = ref<string>('')
const activeTab = ref<ConfigTab>('httpServers')
const config = ref<OneBotConfig | null>(null)
const loading = ref(false)
const saving = ref(false)
const expandedKeys = reactive<Record<string, boolean>>({})

const currentAdapters = computed<AdapterRuntimeStatus[]>(() => {
  const conn = appStore.connections.find((c) => c.botId === selectedBotId.value)
  return conn?.adapters || []
})

function findRuntimeStatus(kind: string, name: string): AdapterRuntimeStatus | undefined {
  return currentAdapters.value.find((a) => a.kind === kind && a.name === name)
}

function toggleExpand(key: string) {
  expandedKeys[key] = !expandedKeys[key]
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
    pushToast(e instanceof Error ? e.message : '读取网关配置失败', 'error')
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
      pushToast(res.message || '配置已保存并热重载', 'success')
    }
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '保存配置失败', 'error')
  } finally {
    saving.value = false
  }
}

function addHttpServer() {
  if (!config.value) return
  const idx = config.value.networks.httpServers.length
  const name = `http-server-${idx + 1}`
  config.value.networks.httpServers.push({
    name,
    enabled: true,
    host: '127.0.0.1',
    port: 5700 + idx,
    path: '/',
    enableWebSocket: true,
    enableSse: true,
    maxPayloadBytes: 16 * 1024 * 1024,
    accessToken: '',
    messageFormat: 'array',
    reportSelfMessage: false,
  })
  expandedKeys[`httpServers-${idx}`] = true
}

function addHttpClient() {
  if (!config.value) return
  const idx = config.value.networks.httpClients.length
  config.value.networks.httpClients.push({
    name: `webhook-${idx + 1}`,
    enabled: true,
    url: 'http://127.0.0.1:8080/onebot/v11/webhook',
    timeoutMs: 8000,
    accessToken: '',
    messageFormat: 'array',
    reportSelfMessage: false,
  })
  expandedKeys[`httpClients-${idx}`] = true
}

function addWsServer() {
  if (!config.value) return
  const idx = config.value.networks.wsServers.length
  config.value.networks.wsServers.push({
    name: `ws-server-${idx + 1}`,
    enabled: true,
    host: '127.0.0.1',
    port: 6700 + idx,
    path: '/',
    role: 'Universal',
    maxPayloadBytes: 16 * 1024 * 1024,
    accessToken: '',
    messageFormat: 'array',
    reportSelfMessage: false,
  })
  expandedKeys[`wsServers-${idx}`] = true
}

function addWsClient() {
  if (!config.value) return
  const idx = config.value.networks.wsClients.length
  config.value.networks.wsClients.push({
    name: `ws-reverse-${idx + 1}`,
    enabled: true,
    url: 'ws://127.0.0.1:8080/onebot/v11/ws',
    role: 'Universal',
    reconnectIntervalMs: 3000,
    maxPayloadBytes: 16 * 1024 * 1024,
    accessToken: '',
    messageFormat: 'array',
    reportSelfMessage: false,
  })
  expandedKeys[`wsClients-${idx}`] = true
}

onMounted(async () => {
  await ensureAccountsLoaded()
  const queryId = typeof route.query.botId === 'string' ? route.query.botId : ''
  if (queryId && appStore.accounts.some((a) => a.botId === queryId)) {
    selectedBotId.value = queryId
  } else if (appStore.accounts[0]) {
    selectedBotId.value = appStore.accounts[0].botId
  }
})
</script>

<template>
  <div class="space-y-4">
    <!-- Single Unified Header Bar: Tabs + Instance Selector + Save -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div v-if="config" class="md-tabs">
        <button
          type="button"
          class="md-tab"
          :class="activeTab === 'httpServers' ? 'md-tab-active' : ''"
          @click="activeTab = 'httpServers'"
        >
          HTTP ({{ config.networks.httpServers.length }})
        </button>
        <button
          type="button"
          class="md-tab"
          :class="activeTab === 'httpClients' ? 'md-tab-active' : ''"
          @click="activeTab = 'httpClients'"
        >
          Webhook ({{ config.networks.httpClients.length }})
        </button>
        <button
          type="button"
          class="md-tab"
          :class="activeTab === 'wsServers' ? 'md-tab-active' : ''"
          @click="activeTab = 'wsServers'"
        >
          正向 WS ({{ config.networks.wsServers.length }})
        </button>
        <button
          type="button"
          class="md-tab"
          :class="activeTab === 'wsClients' ? 'md-tab-active' : ''"
          @click="activeTab = 'wsClients'"
        >
          反向 WS ({{ config.networks.wsClients.length }})
        </button>
        <button
          type="button"
          class="md-tab"
          :class="activeTab === 'general' ? 'md-tab-active' : ''"
          @click="activeTab = 'general'"
        >
          通用策略
        </button>
      </div>
      <div v-else />

      <div class="flex flex-wrap items-center gap-2">
        <select
          v-model="selectedBotId"
          class="md-field md-field-sm w-auto min-w-48 font-mono"
          :disabled="appStore.accounts.length === 0"
        >
          <option v-if="appStore.accounts.length === 0" value="">暂无实例</option>
          <option
            v-for="acc in appStore.accounts"
            :key="acc.botId"
            :value="acc.botId"
          >
            {{ formatBotOptionLabel(acc) }}
          </option>
        </select>

        <button
          type="button"
          class="md-icon-btn md-icon-btn-sm"
          title="重新加载"
          :disabled="!selectedBotId || loading"
          @click="loadConfig(selectedBotId)"
        >
          <RefreshCw class="w-4 h-4" :class="loading ? 'animate-spin' : ''" />
        </button>

        <button
          type="button"
          class="md-btn-filled md-btn-sm"
          :disabled="!selectedBotId || !config || saving"
          @click="saveConfig"
        >
          <Save class="w-4 h-4" />
          <span>{{ saving ? '重载中...' : '保存重载' }}</span>
        </button>
      </div>
    </div>

    <div v-if="!config" class="md-pane p-10 text-center md-caption">
      请先在「实例」页面创建机器人实例
    </div>

    <template v-else>
      <!-- Tab 1: HTTP Servers -->
      <div v-if="activeTab === 'httpServers'" class="space-y-3">
        <div class="flex items-center justify-between px-1">
          <span class="md-caption">提供 OneBot v11 HTTP API、SSE 事件流与同端口 WS 升级</span>
          <button type="button" class="md-btn-tonal md-btn-sm" @click="addHttpServer">
            <Plus class="w-4 h-4" />
            <span>新增</span>
          </button>
        </div>

        <div v-if="config.networks.httpServers.length === 0" class="md-pane p-8 text-center md-caption">
          尚未配置 HTTP 服务端
        </div>

        <div v-else class="md-list">
          <div v-for="(srv, idx) in config.networks.httpServers" :key="idx">
            <div class="md-list-row">
              <div class="flex items-center gap-3 min-w-0">
                <input v-model="srv.enabled" type="checkbox" class="md-switch" />
                <button
                  type="button"
                  class="text-left min-w-0 cursor-pointer"
                  @click="toggleExpand(`httpServers-${idx}`)"
                >
                  <div class="flex items-center gap-2">
                    <span class="md-body font-mono font-medium truncate">{{ srv.name }}</span>
                    <span
                      v-if="findRuntimeStatus('httpServers', srv.name)"
                      class="md-badge font-mono"
                      :class="adapterBadgeClass(findRuntimeStatus('httpServers', srv.name)!.status)"
                    >
                      {{ findRuntimeStatus('httpServers', srv.name)!.status }}
                    </span>
                  </div>
                  <div class="md-caption font-mono truncate">
                    http://{{ srv.host }}:{{ srv.port }}{{ srv.path }}
                  </div>
                </button>
              </div>

              <div class="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  class="md-icon-btn md-icon-btn-sm"
                  @click="toggleExpand(`httpServers-${idx}`)"
                >
                  <ChevronUp v-if="expandedKeys[`httpServers-${idx}`]" class="w-4 h-4" />
                  <ChevronDown v-else class="w-4 h-4" />
                </button>
                <button
                  type="button"
                  class="md-icon-btn md-icon-btn-sm hover:text-md-error"
                  title="删除"
                  @click="config.networks.httpServers.splice(idx, 1)"
                >
                  <Trash2 class="w-4 h-4" />
                </button>
              </div>
            </div>

            <div v-if="expandedKeys[`httpServers-${idx}`]" class="px-4.5 pb-4 pt-1 space-y-3">
              <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2.5">
                <div class="space-y-1">
                  <label class="md-caption block">名称</label>
                  <input v-model="srv.name" type="text" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">监听地址</label>
                  <input v-model="srv.host" type="text" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">端口</label>
                  <input v-model.number="srv.port" type="number" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">路径</label>
                  <input v-model="srv.path" type="text" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">消息格式</label>
                  <select v-model="srv.messageFormat" class="md-field md-field-sm">
                    <option value="array">array (消息段)</option>
                    <option value="string">string (CQ 码)</option>
                  </select>
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">最大负载 (Bytes)</label>
                  <input
                    v-model.number="srv.maxPayloadBytes"
                    type="number"
                    min="1024"
                    class="md-field md-field-sm font-mono"
                  />
                </div>
                <div class="space-y-1 sm:col-span-2">
                  <label class="md-caption block">Access Token（可选）</label>
                  <input
                    v-model="srv.accessToken"
                    type="password"
                    placeholder="留空不鉴权"
                    class="md-field md-field-sm font-mono"
                  />
                </div>
              </div>

              <div class="flex flex-wrap items-center gap-5 pt-1">
                <label class="inline-flex items-center gap-2 cursor-pointer">
                  <input v-model="srv.enableSse" type="checkbox" class="md-switch" />
                  <span class="md-label">启用 SSE (/_events)</span>
                </label>
                <label class="inline-flex items-center gap-2 cursor-pointer">
                  <input v-model="srv.enableWebSocket" type="checkbox" class="md-switch" />
                  <span class="md-label">同端口 WS 升级</span>
                </label>
                <label class="inline-flex items-center gap-2 cursor-pointer">
                  <input v-model="srv.reportSelfMessage" type="checkbox" class="md-switch" />
                  <span class="md-label">上报自身消息</span>
                </label>
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- Tab 2: HTTP Webhook Clients -->
      <div v-else-if="activeTab === 'httpClients'" class="space-y-3">
        <div class="flex items-center justify-between px-1">
          <span class="md-caption">向外部业务后端推送事件，支持 HMAC-SHA1 签名与快速操作</span>
          <button type="button" class="md-btn-tonal md-btn-sm" @click="addHttpClient">
            <Plus class="w-4 h-4" />
            <span>新增</span>
          </button>
        </div>

        <div v-if="config.networks.httpClients.length === 0" class="md-pane p-8 text-center md-caption">
          尚未配置 Webhook 节点
        </div>

        <div v-else class="md-list">
          <div v-for="(cli, idx) in config.networks.httpClients" :key="idx">
            <div class="md-list-row">
              <div class="flex items-center gap-3 min-w-0">
                <input v-model="cli.enabled" type="checkbox" class="md-switch" />
                <button
                  type="button"
                  class="text-left min-w-0 cursor-pointer"
                  @click="toggleExpand(`httpClients-${idx}`)"
                >
                  <div class="flex items-center gap-2">
                    <span class="md-body font-mono font-medium truncate">{{ cli.name }}</span>
                    <span
                      v-if="findRuntimeStatus('httpClients', cli.name)"
                      class="md-badge font-mono"
                      :class="adapterBadgeClass(findRuntimeStatus('httpClients', cli.name)!.status)"
                    >
                      {{ findRuntimeStatus('httpClients', cli.name)!.status }}
                    </span>
                  </div>
                  <div class="md-caption font-mono truncate">{{ cli.url }}</div>
                </button>
              </div>

              <div class="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  class="md-icon-btn md-icon-btn-sm"
                  @click="toggleExpand(`httpClients-${idx}`)"
                >
                  <ChevronUp v-if="expandedKeys[`httpClients-${idx}`]" class="w-4 h-4" />
                  <ChevronDown v-else class="w-4 h-4" />
                </button>
                <button
                  type="button"
                  class="md-icon-btn md-icon-btn-sm hover:text-md-error"
                  title="删除"
                  @click="config.networks.httpClients.splice(idx, 1)"
                >
                  <Trash2 class="w-4 h-4" />
                </button>
              </div>
            </div>

            <div v-if="expandedKeys[`httpClients-${idx}`]" class="px-4.5 pb-4 pt-1 space-y-3">
              <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2.5">
                <div class="space-y-1">
                  <label class="md-caption block">名称</label>
                  <input v-model="cli.name" type="text" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1 sm:col-span-2">
                  <label class="md-caption block">Webhook URL</label>
                  <input v-model="cli.url" type="text" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">超时 (ms)</label>
                  <input v-model.number="cli.timeoutMs" type="number" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">消息格式</label>
                  <select v-model="cli.messageFormat" class="md-field md-field-sm">
                    <option value="array">array</option>
                    <option value="string">string</option>
                  </select>
                </div>
                <div class="space-y-1 sm:col-span-3">
                  <label class="md-caption block">Secret / Access Token（可选）</label>
                  <input v-model="cli.accessToken" type="password" class="md-field md-field-sm font-mono" />
                </div>
              </div>

              <label class="inline-flex items-center gap-2 cursor-pointer pt-1">
                <input v-model="cli.reportSelfMessage" type="checkbox" class="md-switch" />
                <span class="md-label">上报自身消息</span>
              </label>
            </div>
          </div>
        </div>
      </div>

      <!-- Tab 3: Forward WS Servers -->
      <div v-else-if="activeTab === 'wsServers'" class="space-y-3">
        <div class="flex items-center justify-between px-1">
          <span class="md-caption">正向 WebSocket 监听，支持 Universal / Api / Event 角色</span>
          <button type="button" class="md-btn-tonal md-btn-sm" @click="addWsServer">
            <Plus class="w-4 h-4" />
            <span>新增</span>
          </button>
        </div>

        <div v-if="config.networks.wsServers.length === 0" class="md-pane p-8 text-center md-caption">
          尚未配置正向 WebSocket
        </div>

        <div v-else class="md-list">
          <div v-for="(ws, idx) in config.networks.wsServers" :key="idx">
            <div class="md-list-row">
              <div class="flex items-center gap-3 min-w-0">
                <input v-model="ws.enabled" type="checkbox" class="md-switch" />
                <button
                  type="button"
                  class="text-left min-w-0 cursor-pointer"
                  @click="toggleExpand(`wsServers-${idx}`)"
                >
                  <div class="flex items-center gap-2">
                    <span class="md-body font-mono font-medium truncate">{{ ws.name }}</span>
                    <span class="md-badge md-badge-neutral font-mono">{{ ws.role }}</span>
                    <span
                      v-if="findRuntimeStatus('wsServers', ws.name)"
                      class="md-badge font-mono"
                      :class="adapterBadgeClass(findRuntimeStatus('wsServers', ws.name)!.status)"
                    >
                      {{ findRuntimeStatus('wsServers', ws.name)!.status }}
                    </span>
                  </div>
                  <div class="md-caption font-mono truncate">
                    ws://{{ ws.host }}:{{ ws.port }}{{ ws.path }}
                  </div>
                </button>
              </div>

              <div class="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  class="md-icon-btn md-icon-btn-sm"
                  @click="toggleExpand(`wsServers-${idx}`)"
                >
                  <ChevronUp v-if="expandedKeys[`wsServers-${idx}`]" class="w-4 h-4" />
                  <ChevronDown v-else class="w-4 h-4" />
                </button>
                <button
                  type="button"
                  class="md-icon-btn md-icon-btn-sm hover:text-md-error"
                  title="删除"
                  @click="config.networks.wsServers.splice(idx, 1)"
                >
                  <Trash2 class="w-4 h-4" />
                </button>
              </div>
            </div>

            <div v-if="expandedKeys[`wsServers-${idx}`]" class="px-4.5 pb-4 pt-1 space-y-3">
              <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2.5">
                <div class="space-y-1">
                  <label class="md-caption block">名称</label>
                  <input v-model="ws.name" type="text" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">Host</label>
                  <input v-model="ws.host" type="text" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">Port</label>
                  <input v-model.number="ws.port" type="number" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">Path</label>
                  <input v-model="ws.path" type="text" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">角色</label>
                  <select v-model="ws.role" class="md-field md-field-sm">
                    <option value="Universal">Universal (双向)</option>
                    <option value="Api">Api (仅动作)</option>
                    <option value="Event">Event (仅事件)</option>
                  </select>
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">消息格式</label>
                  <select v-model="ws.messageFormat" class="md-field md-field-sm">
                    <option value="array">array</option>
                    <option value="string">string</option>
                  </select>
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">最大负载 (Bytes)</label>
                  <input
                    v-model.number="ws.maxPayloadBytes"
                    type="number"
                    min="1024"
                    class="md-field md-field-sm font-mono"
                  />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">Access Token</label>
                  <input v-model="ws.accessToken" type="password" class="md-field md-field-sm font-mono" />
                </div>
              </div>

              <label class="inline-flex items-center gap-2 cursor-pointer pt-1">
                <input v-model="ws.reportSelfMessage" type="checkbox" class="md-switch" />
                <span class="md-label">上报自身消息</span>
              </label>
            </div>
          </div>
        </div>
      </div>

      <!-- Tab 4: Reverse WS Clients -->
      <div v-else-if="activeTab === 'wsClients'" class="space-y-3">
        <div class="flex items-center justify-between px-1">
          <span class="md-caption">主动连接下游业务框架（如 NoneBot2 / Koishi），断线自动重连</span>
          <button type="button" class="md-btn-tonal md-btn-sm" @click="addWsClient">
            <Plus class="w-4 h-4" />
            <span>新增</span>
          </button>
        </div>

        <div v-if="config.networks.wsClients.length === 0" class="md-pane p-8 text-center md-caption">
          尚未配置反向 WebSocket
        </div>

        <div v-else class="md-list">
          <div v-for="(wsc, idx) in config.networks.wsClients" :key="idx">
            <div class="md-list-row">
              <div class="flex items-center gap-3 min-w-0">
                <input v-model="wsc.enabled" type="checkbox" class="md-switch" />
                <button
                  type="button"
                  class="text-left min-w-0 cursor-pointer"
                  @click="toggleExpand(`wsClients-${idx}`)"
                >
                  <div class="flex items-center gap-2">
                    <span class="md-body font-mono font-medium truncate">{{ wsc.name }}</span>
                    <span class="md-badge md-badge-neutral font-mono">{{ wsc.role }}</span>
                    <span
                      v-if="findRuntimeStatus('wsClients', wsc.name)"
                      class="md-badge font-mono"
                      :class="adapterBadgeClass(findRuntimeStatus('wsClients', wsc.name)!.status)"
                    >
                      {{ findRuntimeStatus('wsClients', wsc.name)!.status }}
                    </span>
                  </div>
                  <div class="md-caption font-mono truncate">{{ wsc.url }}</div>
                </button>
              </div>

              <div class="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  class="md-icon-btn md-icon-btn-sm"
                  @click="toggleExpand(`wsClients-${idx}`)"
                >
                  <ChevronUp v-if="expandedKeys[`wsClients-${idx}`]" class="w-4 h-4" />
                  <ChevronDown v-else class="w-4 h-4" />
                </button>
                <button
                  type="button"
                  class="md-icon-btn md-icon-btn-sm hover:text-md-error"
                  title="删除"
                  @click="config.networks.wsClients.splice(idx, 1)"
                >
                  <Trash2 class="w-4 h-4" />
                </button>
              </div>
            </div>

            <div v-if="expandedKeys[`wsClients-${idx}`]" class="px-4.5 pb-4 pt-1 space-y-3">
              <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2.5">
                <div class="space-y-1">
                  <label class="md-caption block">名称</label>
                  <input v-model="wsc.name" type="text" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1 sm:col-span-2">
                  <label class="md-caption block">远端 WS URL</label>
                  <input v-model="wsc.url" type="text" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">重连间隔 (ms)</label>
                  <input v-model.number="wsc.reconnectIntervalMs" type="number" class="md-field md-field-sm font-mono" />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">角色</label>
                  <select v-model="wsc.role" class="md-field md-field-sm">
                    <option value="Universal">Universal</option>
                    <option value="Api">Api</option>
                    <option value="Event">Event</option>
                  </select>
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">消息格式</label>
                  <select v-model="wsc.messageFormat" class="md-field md-field-sm">
                    <option value="array">array</option>
                    <option value="string">string</option>
                  </select>
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">最大负载 (Bytes)</label>
                  <input
                    v-model.number="wsc.maxPayloadBytes"
                    type="number"
                    min="1024"
                    class="md-field md-field-sm font-mono"
                  />
                </div>
                <div class="space-y-1">
                  <label class="md-caption block">Access Token</label>
                  <input v-model="wsc.accessToken" type="password" class="md-field md-field-sm font-mono" />
                </div>
              </div>

              <label class="inline-flex items-center gap-2 cursor-pointer pt-1">
                <input v-model="wsc.reportSelfMessage" type="checkbox" class="md-switch" />
                <span class="md-label">上报自身消息</span>
              </label>
            </div>
          </div>
        </div>
      </div>

      <!-- Tab 5: General & Runtime Status -->
      <div v-else class="grid grid-cols-1 lg:grid-cols-12 gap-5 items-start">
        <div class="lg:col-span-7 space-y-2.5">
          <h3 class="md-title px-1">通用策略</h3>

          <div class="md-list">
            <label class="md-list-row cursor-pointer">
              <div>
                <div class="md-body font-medium">启用状态触发指令</div>
                <div class="md-caption">收到指定触发词时自动回复运行状态</div>
              </div>
              <input v-model="config.statusCommand.enabled" type="checkbox" class="md-switch" />
            </label>

            <div v-if="config.statusCommand.enabled" class="p-4 grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div class="space-y-1">
                <label class="md-caption block">触发词</label>
                <input v-model="config.statusCommand.trigger" type="text" class="md-field md-field-sm font-mono" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">冷却时间 (秒)</label>
                <input
                  v-model.number="config.statusCommand.cooldownSeconds"
                  type="number"
                  class="md-field md-field-sm font-mono"
                />
              </div>
            </div>

            <label v-if="config.statusCommand.enabled" class="md-list-row cursor-pointer">
              <div>
                <div class="md-body font-medium">拦截状态指令</div>
                <div class="md-caption">不继续向下游插件广播该条消息</div>
              </div>
              <input v-model="config.statusCommand.swallow" type="checkbox" class="md-switch" />
            </label>

            <label class="md-list-row cursor-pointer">
              <div>
                <div class="md-body font-medium">SQLite 消息与媒体持久化</div>
                <div class="md-caption">支撑 get_msg 与历史消息查询，关闭后跳过落盘</div>
              </div>
              <input v-model="config.historySync.enabled" type="checkbox" class="md-switch" />
            </label>
          </div>
        </div>

        <div class="lg:col-span-5 space-y-2.5">
          <h3 class="md-title px-1">节点运行状态</h3>

          <div v-if="currentAdapters.length === 0" class="md-pane p-6 text-center md-caption">
            当前实例尚未启用网络节点
          </div>

          <div v-else class="md-list">
            <div
              v-for="ad in currentAdapters"
              :key="`${ad.kind}-${ad.name}`"
              class="md-list-row"
            >
              <div class="min-w-0 space-y-0.5">
                <div class="md-body font-mono font-medium truncate">{{ ad.name }}</div>
                <div class="md-caption truncate">{{ ad.kind }} · {{ ad.detail }}</div>
                <div v-if="ad.lastError" class="text-xs text-md-error break-words">
                  {{ ad.lastError }}
                </div>
              </div>
              <span
                class="md-badge font-mono shrink-0"
                :class="adapterBadgeClass(ad.status)"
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
