<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import { onBeforeRouteLeave, useRoute, useRouter } from 'vue-router'
import { Plus, RefreshCw, Save } from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { AdapterRuntimeStatus, OneBotConfig } from '../api/types'
import GatewayNodeCard from '../components/GatewayNodeCard.vue'
import MdDialog from '../components/MdDialog.vue'
import MdNumberField from '../components/MdNumberField.vue'
import MdPasswordField from '../components/MdPasswordField.vue'
import MdSelect, { type SelectOption } from '../components/MdSelect.vue'
import {
  appStore,
  ensureAccountsLoaded,
  pushToast,
  refreshAccountsAndConnections,
  refreshConnectionsOnly,
} from '../stores/app'
import { formatBotOptionLabel } from '../utils/format'

type ConfigTab = 'httpServers' | 'httpClients' | 'wsServers' | 'wsClients' | 'general'
type MsgFmt = 'array' | 'string'
type WsRoleType = 'Universal' | 'Api' | 'Event'

type UnsavedPrompt =
  | { kind: 'switchBot'; nextBotId: string }
  | { kind: 'leaveRoute'; targetPath: string }

const messageFormatOptions: SelectOption<MsgFmt>[] = [
  { value: 'array', label: 'array (消息段)' },
  { value: 'string', label: 'string (CQ 码)' },
]

const wsRoleOptions: SelectOption<WsRoleType>[] = [
  { value: 'Universal', label: 'Universal (双向)' },
  { value: 'Api', label: 'Api (仅动作)' },
  { value: 'Event', label: 'Event (仅事件)' },
]

const route = useRoute()
const router = useRouter()

const selectedBotId = ref<string>('')
const activeTab = ref<ConfigTab>('httpServers')
const config = ref<OneBotConfig | null>(null)
const savedSnapshot = ref<string>('')
const loading = ref(false)
const saving = ref(false)
const expandedKeys = reactive<Record<string, boolean>>({})
const unsavedPrompt = ref<UnsavedPrompt | null>(null)

let allowLeaveOnce = false
let connPollTimer: number | null = null
const followUpTimers: number[] = []

const botSelectOptions = computed<SelectOption[]>(() =>
  appStore.accounts.map((acc) => ({
    value: acc.botId,
    label: formatBotOptionLabel(acc),
  })),
)

const currentAdapters = computed<AdapterRuntimeStatus[]>(() => {
  const conn = appStore.connections.find((c) => c.botId === selectedBotId.value)
  return conn?.adapters || []
})

const isDirty = computed(() => {
  if (!config.value) return false
  return JSON.stringify(config.value) !== savedSnapshot.value
})

function findRuntimeStatus(kind: string, name: string): AdapterRuntimeStatus | undefined {
  return currentAdapters.value.find((a) => a.kind === kind && a.name === name)
}

function toggleExpand(key: string) {
  expandedKeys[key] = !expandedKeys[key]
}

function clearFollowUpTimers() {
  while (followUpTimers.length > 0) {
    const id = followUpTimers.pop()
    if (id !== undefined) window.clearTimeout(id)
  }
}

function schedulePostReloadSync() {
  clearFollowUpTimers()
  for (const delayMs of [600, 1800, 3500]) {
    followUpTimers.push(
      window.setTimeout(() => {
        void refreshConnectionsOnly()
      }, delayMs),
    )
  }
}

async function loadConfig(botId: string) {
  if (!botId) {
    config.value = null
    savedSnapshot.value = ''
    return
  }
  loading.value = true
  try {
    const [res] = await Promise.all([
      apiFetch<{ config: OneBotConfig }>(`/api/config/${botId}`),
      refreshConnectionsOnly(),
    ])
    config.value = res.config
    savedSnapshot.value = JSON.stringify(res.config)
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '读取网关配置失败', 'error')
  } finally {
    loading.value = false
  }
}

async function saveConfig(): Promise<boolean> {
  if (!selectedBotId.value || !config.value) return false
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
    savedSnapshot.value = JSON.stringify(config.value)
    await refreshAccountsAndConnections()
    schedulePostReloadSync()
    if (res.errors && res.errors.length > 0) {
      pushToast(`部分节点启动失败：${res.errors.join('; ')}`, 'error')
    } else {
      pushToast(res.message || '配置已保存并热重载', 'success')
    }
    return true
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '保存配置失败', 'error')
    return false
  } finally {
    saving.value = false
  }
}

function applyBotSwitch(nextId: string) {
  selectedBotId.value = nextId
  const nextQuery = { ...route.query, botId: nextId }
  void router.replace({ path: route.path, query: nextQuery })
  void loadConfig(nextId)
}

function requestBotSwitch(nextId: string) {
  if (!nextId || nextId === selectedBotId.value) return
  if (isDirty.value) {
    unsavedPrompt.value = { kind: 'switchBot', nextBotId: nextId }
    return
  }
  applyBotSwitch(nextId)
}

function discardAndProceed() {
  const prompt = unsavedPrompt.value
  unsavedPrompt.value = null
  if (!prompt) return
  if (prompt.kind === 'switchBot') {
    applyBotSwitch(prompt.nextBotId)
  } else {
    allowLeaveOnce = true
    void router.push(prompt.targetPath)
  }
}

async function saveAndProceed() {
  const prompt = unsavedPrompt.value
  if (!prompt) return
  const ok = await saveConfig()
  if (!ok) return
  unsavedPrompt.value = null
  if (prompt.kind === 'switchBot') {
    applyBotSwitch(prompt.nextBotId)
  } else {
    allowLeaveOnce = true
    void router.push(prompt.targetPath)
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

function onWindowKeydown(ev: KeyboardEvent) {
  if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 's') {
    if (!selectedBotId.value || !config.value || saving.value) return
    ev.preventDefault()
    void saveConfig()
  }
}

function onBeforeUnload(ev: BeforeUnloadEvent) {
  if (isDirty.value) {
    ev.preventDefault()
  }
}

onBeforeRouteLeave((to) => {
  if (!isDirty.value || allowLeaveOnce) {
    allowLeaveOnce = false
    return true
  }
  unsavedPrompt.value = { kind: 'leaveRoute', targetPath: to.fullPath }
  return false
})

onMounted(async () => {
  window.addEventListener('keydown', onWindowKeydown)
  window.addEventListener('beforeunload', onBeforeUnload)

  await ensureAccountsLoaded()
  const queryId = typeof route.query.botId === 'string' ? route.query.botId : ''
  const initialId =
    queryId && appStore.accounts.some((a) => a.botId === queryId)
      ? queryId
      : appStore.accounts[0]?.botId || ''

  if (initialId) {
    selectedBotId.value = initialId
    await loadConfig(initialId)
  }

  connPollTimer = window.setInterval(() => {
    void refreshConnectionsOnly()
  }, 3000)
})

onUnmounted(() => {
  window.removeEventListener('keydown', onWindowKeydown)
  window.removeEventListener('beforeunload', onBeforeUnload)
  if (connPollTimer !== null) {
    window.clearInterval(connPollTimer)
  }
  clearFollowUpTimers()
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
        <span v-if="isDirty" class="md-badge md-badge-warn">未保存</span>

        <MdSelect
          :model-value="selectedBotId"
          :options="botSelectOptions"
          placeholder="暂无实例"
          size="sm"
          mono
          :disabled="appStore.accounts.length === 0"
          class="w-auto min-w-56"
          @update:model-value="requestBotSwitch"
        />

        <button
          type="button"
          class="md-icon-btn md-icon-btn-sm"
          title="重新读取服务端配置"
          :disabled="!selectedBotId || loading"
          @click="loadConfig(selectedBotId)"
        >
          <RefreshCw class="w-4 h-4" :class="loading ? 'animate-spin' : ''" />
        </button>

        <button
          type="button"
          class="md-btn-sm"
          :class="isDirty ? 'md-btn-filled' : 'md-btn-tonal'"
          :disabled="!selectedBotId || !config || saving"
          title="保存并热重载 (Ctrl+S)"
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
          <GatewayNodeCard
            v-for="(srv, idx) in config.networks.httpServers"
            :key="idx"
            v-model:enabled="srv.enabled"
            :name="srv.name"
            :endpoint="`http://${srv.host}:${srv.port}${srv.path}`"
            :runtime-status="findRuntimeStatus('httpServers', srv.name)"
            :expanded="Boolean(expandedKeys[`httpServers-${idx}`])"
            @toggle="toggleExpand(`httpServers-${idx}`)"
            @remove="config.networks.httpServers.splice(idx, 1)"
          >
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
                <MdNumberField v-model="srv.port" :min="1" :max="65535" size="sm" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">路径</label>
                <input v-model="srv.path" type="text" class="md-field md-field-sm font-mono" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">消息格式</label>
                <MdSelect
                  v-model="srv.messageFormat"
                  :options="messageFormatOptions"
                  size="sm"
                />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">最大负载 (Bytes)</label>
                <MdNumberField
                  v-model="srv.maxPayloadBytes"
                  :min="1024"
                  :step="1048576"
                  size="sm"
                />
              </div>
              <div class="space-y-1 sm:col-span-2">
                <label class="md-caption block">Access Token（可选）</label>
                <MdPasswordField
                  v-model="srv.accessToken"
                  size="sm"
                  mono
                  placeholder="留空不鉴权"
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
          </GatewayNodeCard>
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
          <GatewayNodeCard
            v-for="(cli, idx) in config.networks.httpClients"
            :key="idx"
            v-model:enabled="cli.enabled"
            :name="cli.name"
            :endpoint="cli.url"
            :runtime-status="findRuntimeStatus('httpClients', cli.name)"
            :expanded="Boolean(expandedKeys[`httpClients-${idx}`])"
            @toggle="toggleExpand(`httpClients-${idx}`)"
            @remove="config.networks.httpClients.splice(idx, 1)"
          >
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
                <MdNumberField v-model="cli.timeoutMs" :min="500" :step="500" size="sm" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">消息格式</label>
                <MdSelect
                  v-model="cli.messageFormat"
                  :options="messageFormatOptions"
                  size="sm"
                />
              </div>
              <div class="space-y-1 sm:col-span-3">
                <label class="md-caption block">Secret / Access Token（可选）</label>
                <MdPasswordField
                  v-model="cli.accessToken"
                  size="sm"
                  mono
                  placeholder="留空不签名"
                />
              </div>
            </div>

            <label class="inline-flex items-center gap-2 cursor-pointer pt-1">
              <input v-model="cli.reportSelfMessage" type="checkbox" class="md-switch" />
              <span class="md-label">上报自身消息</span>
            </label>
          </GatewayNodeCard>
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
          <GatewayNodeCard
            v-for="(ws, idx) in config.networks.wsServers"
            :key="idx"
            v-model:enabled="ws.enabled"
            :name="ws.name"
            :role-badge="ws.role"
            :endpoint="`ws://${ws.host}:${ws.port}${ws.path}`"
            :runtime-status="findRuntimeStatus('wsServers', ws.name)"
            :expanded="Boolean(expandedKeys[`wsServers-${idx}`])"
            @toggle="toggleExpand(`wsServers-${idx}`)"
            @remove="config.networks.wsServers.splice(idx, 1)"
          >
            <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2.5">
              <div class="space-y-1">
                <label class="md-caption block">名称</label>
                <input v-model="ws.name" type="text" class="md-field md-field-sm font-mono" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">监听地址</label>
                <input v-model="ws.host" type="text" class="md-field md-field-sm font-mono" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">端口</label>
                <MdNumberField v-model="ws.port" :min="1" :max="65535" size="sm" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">路径</label>
                <input v-model="ws.path" type="text" class="md-field md-field-sm font-mono" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">角色</label>
                <MdSelect v-model="ws.role" :options="wsRoleOptions" size="sm" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">消息格式</label>
                <MdSelect
                  v-model="ws.messageFormat"
                  :options="messageFormatOptions"
                  size="sm"
                />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">最大负载 (Bytes)</label>
                <MdNumberField
                  v-model="ws.maxPayloadBytes"
                  :min="1024"
                  :step="1048576"
                  size="sm"
                />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">Access Token（可选）</label>
                <MdPasswordField
                  v-model="ws.accessToken"
                  size="sm"
                  mono
                  placeholder="留空不鉴权"
                />
              </div>
            </div>

            <label class="inline-flex items-center gap-2 cursor-pointer pt-1">
              <input v-model="ws.reportSelfMessage" type="checkbox" class="md-switch" />
              <span class="md-label">上报自身消息</span>
            </label>
          </GatewayNodeCard>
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
          <GatewayNodeCard
            v-for="(wsc, idx) in config.networks.wsClients"
            :key="idx"
            v-model:enabled="wsc.enabled"
            :name="wsc.name"
            :role-badge="wsc.role"
            :endpoint="wsc.url"
            :runtime-status="findRuntimeStatus('wsClients', wsc.name)"
            :expanded="Boolean(expandedKeys[`wsClients-${idx}`])"
            @toggle="toggleExpand(`wsClients-${idx}`)"
            @remove="config.networks.wsClients.splice(idx, 1)"
          >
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
                <MdNumberField
                  v-model="wsc.reconnectIntervalMs"
                  :min="1000"
                  :step="500"
                  size="sm"
                />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">角色</label>
                <MdSelect v-model="wsc.role" :options="wsRoleOptions" size="sm" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">消息格式</label>
                <MdSelect
                  v-model="wsc.messageFormat"
                  :options="messageFormatOptions"
                  size="sm"
                />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">最大负载 (Bytes)</label>
                <MdNumberField
                  v-model="wsc.maxPayloadBytes"
                  :min="1024"
                  :step="1048576"
                  size="sm"
                />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">Access Token（可选）</label>
                <MdPasswordField
                  v-model="wsc.accessToken"
                  size="sm"
                  mono
                  placeholder="留空不鉴权"
                />
              </div>
            </div>

            <label class="inline-flex items-center gap-2 cursor-pointer pt-1">
              <input v-model="wsc.reportSelfMessage" type="checkbox" class="md-switch" />
              <span class="md-label">上报自身消息</span>
            </label>
          </GatewayNodeCard>
        </div>
      </div>

      <!-- Tab 5: General Policy (Single-Column Clean Layout) -->
      <div v-else class="md-list">
        <label class="md-list-row cursor-pointer">
          <div>
            <div class="md-body font-medium">启用状态触发指令</div>
            <div class="md-caption">收到指定触发词时自动回复运行状态</div>
          </div>
          <input v-model="config.statusCommand.enabled" type="checkbox" class="md-switch" />
        </label>

        <div
          v-if="config.statusCommand.enabled"
          class="p-4 grid grid-cols-1 sm:grid-cols-2 gap-3"
        >
          <div class="space-y-1">
            <label class="md-caption block">触发词</label>
            <input
              v-model="config.statusCommand.trigger"
              type="text"
              class="md-field md-field-sm font-mono"
            />
          </div>
          <div class="space-y-1">
            <label class="md-caption block">冷却时间 (秒)</label>
            <MdNumberField
              v-model="config.statusCommand.cooldownSeconds"
              :min="0"
              :step="1"
              size="sm"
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
    </template>

    <!-- Unsaved Changes Guard Dialog -->
    <MdDialog
      :open="Boolean(unsavedPrompt)"
      :persistent="saving"
      class="space-y-4"
      @close="unsavedPrompt = null"
    >
      <h3 class="md-title-lg">有未保存的网关配置</h3>
      <p class="md-body text-md-on-surface-variant">
        当前网关配置已修改但尚未保存重载，直接离开将丢失这些更改。
      </p>
      <div class="flex flex-wrap items-center justify-end gap-2">
        <button
          type="button"
          class="md-btn-text"
          :disabled="saving"
          @click="unsavedPrompt = null"
        >
          取消
        </button>
        <button
          type="button"
          class="md-btn-danger"
          :disabled="saving"
          @click="discardAndProceed"
        >
          放弃更改
        </button>
        <button
          type="button"
          class="md-btn-filled"
          :disabled="saving"
          @click="saveAndProceed"
        >
          {{ saving ? '保存中...' : '保存并继续' }}
        </button>
      </div>
    </MdDialog>
  </div>
</template>
