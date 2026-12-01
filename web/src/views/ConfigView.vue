<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import { onBeforeRouteLeave, useRoute, useRouter } from 'vue-router'
import { Plus, RefreshCw, Save } from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type {
  AdapterRuntimeStatus,
  HttpClientConfig,
  HttpServerConfig,
  OneBotConfig,
  WsClientConfig,
  WsServerConfig,
} from '../api/types'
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
} from '../stores/app'
import { formatBotOptionLabel } from '../utils/format'

type NetworkKind = 'httpServers' | 'httpClients' | 'wsServers' | 'wsClients'
type ConfigTab = NetworkKind | 'general'
type NetworkItem = HttpServerConfig | HttpClientConfig | WsServerConfig | WsClientConfig
type UnsavedPrompt =
  | { kind: 'switchBot'; nextBotId: string }
  | { kind: 'leaveRoute'; targetPath: string }

const networkMeta: Record<NetworkKind, { label: string; desc: string; empty: string }> = {
  httpServers: {
    label: 'HTTP',
    desc: '提供 OneBot v11 HTTP API、SSE 事件流与同端口 WS 升级',
    empty: '尚未配置 HTTP 服务端',
  },
  httpClients: {
    label: 'Webhook',
    desc: '向外部业务后端推送事件，支持 HMAC-SHA1 签名与快速操作',
    empty: '尚未配置 Webhook 节点',
  },
  wsServers: {
    label: '正向 WS',
    desc: '正向 WebSocket 监听，支持 Universal / Api / Event 角色',
    empty: '尚未配置正向 WebSocket',
  },
  wsClients: {
    label: '反向 WS',
    desc: '主动连接下游业务框架（如 NoneBot2 / Koishi），断线自动重连',
    empty: '尚未配置反向 WebSocket',
  },
}

const networkKinds: NetworkKind[] = ['httpServers', 'httpClients', 'wsServers', 'wsClients']

const messageFormatOptions: SelectOption<'array' | 'string'>[] = [
  { value: 'array', label: 'array (消息段)' },
  { value: 'string', label: 'string (CQ 码)' },
]

const wsRoleOptions: SelectOption<'Universal' | 'Api' | 'Event'>[] = [
  { value: 'Universal', label: 'Universal (双向)' },
  { value: 'Api', label: 'Api (仅动作)' },
  { value: 'Event', label: 'Event (仅事件)' },
]

const route = useRoute()
const router = useRouter()

const selectedBotId = ref('')
const activeTab = ref<ConfigTab>('httpServers')
const config = ref<OneBotConfig | null>(null)
const savedConfig = ref<OneBotConfig | null>(null)
const loading = ref(false)
const saving = ref(false)
const savingNodeUid = ref<string | null>(null)
const savingGeneral = ref(false)
const expandedKeys = reactive<Record<string, boolean>>({})
const unsavedPrompt = ref<UnsavedPrompt | null>(null)

const draftUids = reactive<Record<NetworkKind, string[]>>({
  httpServers: [],
  httpClients: [],
  wsServers: [],
  wsClients: [],
})

const savedUids = reactive<Record<NetworkKind, string[]>>({
  httpServers: [],
  httpClients: [],
  wsServers: [],
  wsClients: [],
})

let nodeUidSeq = 1
function nextNodeUid(): string {
  return `node-${nodeUidSeq++}`
}

function cloneJson<T>(val: T): T {
  return JSON.parse(JSON.stringify(val)) as T
}

let allowLeaveOnce = false

const botSelectOptions = computed<SelectOption[]>(() =>
  appStore.accounts.map((acc) => ({ value: acc.botId, label: formatBotOptionLabel(acc) })),
)

const currentAdapters = computed<AdapterRuntimeStatus[]>(
  () => appStore.connections.find((c) => c.botId === selectedBotId.value)?.adapters || [],
)

const isDirty = computed(
  () =>
    Boolean(config.value && savedConfig.value) &&
    JSON.stringify(config.value) !== JSON.stringify(savedConfig.value),
)

const isGeneralDirty = computed(
  () =>
    Boolean(config.value && savedConfig.value) &&
    (JSON.stringify(config.value!.statusCommand) !==
      JSON.stringify(savedConfig.value!.statusCommand) ||
      JSON.stringify(config.value!.historySync) !== JSON.stringify(savedConfig.value!.historySync)),
)

const isAnySaving = computed(
  () => saving.value || savingNodeUid.value !== null || savingGeneral.value,
)

const activeList = computed<NetworkItem[]>(() =>
  config.value && activeTab.value !== 'general' ? config.value.networks[activeTab.value] : [],
)

function findRuntimeStatus(kind: string, name: string): AdapterRuntimeStatus | undefined {
  return currentAdapters.value.find((a) => a.kind === kind && a.name === name)
}

function formatEndpoint(item: NetworkItem): string {
  if ('url' in item) return item.url
  return `${'enableSse' in item ? 'http' : 'ws'}://${item.host}:${item.port}${item.path}`
}

function isNodeNew(kind: NetworkKind, idx: number): boolean {
  const uid = draftUids[kind][idx]
  return !uid || !savedUids[kind].includes(uid)
}

function isNodeDirty(kind: NetworkKind, idx: number): boolean {
  if (!config.value || !savedConfig.value) return false
  const uid = draftUids[kind][idx]
  if (!uid) return true
  const sIdx = savedUids[kind].indexOf(uid)
  if (sIdx === -1) return true
  const draftItem = config.value.networks[kind][idx]
  const savedItem = savedConfig.value.networks[kind][sIdx]
  return JSON.stringify(draftItem) !== JSON.stringify(savedItem)
}

function resetTrackingFromServer(serverCfg: OneBotConfig) {
  config.value = cloneJson(serverCfg)
  savedConfig.value = cloneJson(serverCfg)
  for (const kind of networkKinds) {
    const uids = serverCfg.networks[kind].map(() => nextNodeUid())
    draftUids[kind] = [...uids]
    savedUids[kind] = [...uids]
  }
}

async function loadConfig(botId: string) {
  if (!botId) {
    config.value = null
    savedConfig.value = null
    for (const kind of networkKinds) {
      draftUids[kind] = []
      savedUids[kind] = []
    }
    return
  }
  loading.value = true
  try {
    const res = await apiFetch<{ config: OneBotConfig }>(`/api/config/${botId}`)
    resetTrackingFromServer(res.config)
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '读取网关配置失败', 'error')
  } finally {
    loading.value = false
  }
}

function validateUniqueNames(cfg: OneBotConfig): string | null {
  for (const kind of networkKinds) {
    const seen = new Set<string>()
    for (const item of cfg.networks[kind]) {
      const name = item.name.trim()
      if (!name) return `${networkMeta[kind].label} 存在未命名的节点，请填写节点名称`
      if (seen.has(name)) return `${networkMeta[kind].label} 中存在重名节点「${name}」`
      seen.add(name)
    }
  }
  return null
}

async function saveSingleNode(kind: NetworkKind, idx: number): Promise<void> {
  if (!selectedBotId.value || !config.value || !savedConfig.value || isAnySaving.value) return
  const uid = draftUids[kind][idx]
  const draftItem = config.value.networks[kind][idx]
  if (!uid || !draftItem) return

  const trimmedName = draftItem.name.trim()
  if (!trimmedName) {
    pushToast('请填写节点名称后再保存', 'error')
    return
  }
  draftItem.name = trimmedName

  const payload = cloneJson(savedConfig.value)
  const sIdx = savedUids[kind].indexOf(uid)
  const targetList = payload.networks[kind] as NetworkItem[]

  const duplicate = targetList.some((it, i) => i !== sIdx && it.name.trim() === trimmedName)
  if (duplicate) {
    pushToast(`${networkMeta[kind].label} 中已存在名为「${trimmedName}」的节点`, 'error')
    return
  }

  const nodeCopy = cloneJson(draftItem)
  if (sIdx >= 0) {
    targetList[sIdx] = nodeCopy
  } else {
    targetList.push(nodeCopy)
  }

  savingNodeUid.value = uid
  try {
    const res = await apiFetch<{
      message?: string
      errors?: string[]
      config?: OneBotConfig
    }>(`/api/config/${selectedBotId.value}`, {
      method: 'POST',
      body: JSON.stringify(payload),
    })
    const persisted = res.config ? cloneJson(res.config) : payload
    savedConfig.value = persisted
    if (sIdx === -1) {
      savedUids[kind].push(uid)
    }
    await refreshAccountsAndConnections()
    if (res.errors?.length) {
      pushToast(`节点「${trimmedName}」启动失败：${res.errors.join('; ')}`, 'error')
    } else {
      pushToast(`节点「${trimmedName}」已保存并单独生效`, 'success')
    }
  } catch (e) {
    pushToast(e instanceof Error ? e.message : `保存节点「${trimmedName}」失败`, 'error')
  } finally {
    savingNodeUid.value = null
  }
}

async function saveGeneralPolicy(): Promise<void> {
  if (!selectedBotId.value || !config.value || !savedConfig.value || isAnySaving.value) return
  const payload = cloneJson(savedConfig.value)
  payload.statusCommand = cloneJson(config.value.statusCommand)
  payload.historySync = cloneJson(config.value.historySync)

  savingGeneral.value = true
  try {
    const res = await apiFetch<{
      message?: string
      errors?: string[]
      config?: OneBotConfig
    }>(`/api/config/${selectedBotId.value}`, {
      method: 'POST',
      body: JSON.stringify(payload),
    })
    savedConfig.value = res.config ? cloneJson(res.config) : payload
    await refreshAccountsAndConnections()
    pushToast('通用策略已保存（现有网关连接不受影响）', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '保存通用策略失败', 'error')
  } finally {
    savingGeneral.value = false
  }
}

async function saveConfig(): Promise<boolean> {
  if (!selectedBotId.value || !config.value || isAnySaving.value) return false
  for (const kind of networkKinds) {
    for (const item of config.value.networks[kind]) {
      item.name = item.name.trim()
    }
  }
  const err = validateUniqueNames(config.value)
  if (err) {
    pushToast(err, 'error')
    return false
  }

  saving.value = true
  try {
    const res = await apiFetch<{
      message?: string
      errors?: string[]
      config?: OneBotConfig
    }>(`/api/config/${selectedBotId.value}`, {
      method: 'POST',
      body: JSON.stringify(config.value),
    })
    const persisted = res.config ? cloneJson(res.config) : cloneJson(config.value)
    config.value = cloneJson(persisted)
    savedConfig.value = cloneJson(persisted)
    for (const kind of networkKinds) {
      savedUids[kind] = [...draftUids[kind]]
    }
    await refreshAccountsAndConnections()
    if (res.errors?.length) {
      pushToast(`部分节点启动失败：${res.errors.join('; ')}`, 'error')
    } else {
      pushToast(res.message || '配置已保存并增量重载', 'success')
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
  void router.replace({ path: route.path, query: { ...route.query, botId: nextId } })
  void loadConfig(nextId)
}

function requestBotSwitch(nextId: string) {
  if (!nextId || nextId === selectedBotId.value) return
  if (isDirty.value) {
    unsavedPrompt.value = { kind: 'switchBot', nextBotId: nextId }
  } else {
    applyBotSwitch(nextId)
  }
}

async function resolveUnsaved(saveFirst: boolean) {
  const prompt = unsavedPrompt.value
  if (!prompt) return
  if (saveFirst && !(await saveConfig())) return
  unsavedPrompt.value = null
  if (prompt.kind === 'switchBot') {
    applyBotSwitch(prompt.nextBotId)
  } else {
    allowLeaveOnce = true
    void router.push(prompt.targetPath)
  }
}

function nextUniqueNodeName(kind: NetworkKind, prefix: string): string {
  const used = new Set<string>()
  for (const item of config.value?.networks[kind] || []) used.add(item.name.trim())
  for (const item of savedConfig.value?.networks[kind] || []) used.add(item.name.trim())
  let n = 1
  while (used.has(`${prefix}-${n}`)) n += 1
  return `${prefix}-${n}`
}

function addNode(kind: NetworkKind) {
  if (!config.value) return
  const nets = config.value.networks
  const idx = nets[kind].length
  const base = { accessToken: '', messageFormat: 'array' as const, reportSelfMessage: false, enabled: true }
  if (kind === 'httpServers') {
    nets.httpServers.push({
      ...base,
      name: nextUniqueNodeName(kind, 'http-server'),
      host: '127.0.0.1',
      port: 5700 + idx,
      path: '/',
      enableWebSocket: true,
      enableSse: true,
      maxPayloadBytes: 16 * 1024 * 1024,
    })
  } else if (kind === 'httpClients') {
    nets.httpClients.push({
      ...base,
      name: nextUniqueNodeName(kind, 'webhook'),
      url: 'http://127.0.0.1:8080/onebot/v11/webhook',
      timeoutMs: 8000,
    })
  } else if (kind === 'wsServers') {
    nets.wsServers.push({
      ...base,
      name: nextUniqueNodeName(kind, 'ws-server'),
      host: '127.0.0.1',
      port: 6700 + idx,
      path: '/',
      role: 'Universal',
      maxPayloadBytes: 16 * 1024 * 1024,
    })
  } else {
    nets.wsClients.push({
      ...base,
      name: nextUniqueNodeName(kind, 'ws-reverse'),
      url: 'ws://127.0.0.1:8080/onebot/v11/ws',
      role: 'Universal',
      reconnectIntervalMs: 3000,
      maxPayloadBytes: 16 * 1024 * 1024,
    })
  }
  const uid = nextNodeUid()
  draftUids[kind].push(uid)
  expandedKeys[uid] = true
}

function removeNode(kind: NetworkKind, idx: number) {
  if (!config.value) return
  config.value.networks[kind].splice(idx, 1)
  const [removedUid] = draftUids[kind].splice(idx, 1)
  if (removedUid) delete expandedKeys[removedUid]
}

function onKeydown(ev: KeyboardEvent) {
  if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 's') {
    if (!selectedBotId.value || !config.value || isAnySaving.value) return
    ev.preventDefault()
    void saveConfig()
  }
}

function onBeforeUnload(ev: BeforeUnloadEvent) {
  if (isDirty.value) ev.preventDefault()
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
  window.addEventListener('keydown', onKeydown)
  window.addEventListener('beforeunload', onBeforeUnload)
  await ensureAccountsLoaded()
  const qId = typeof route.query.botId === 'string' ? route.query.botId : ''
  const initId =
    (qId && appStore.accounts.some((a) => a.botId === qId) ? qId : appStore.accounts[0]?.botId) || ''
  if (initId) {
    selectedBotId.value = initId
    await loadConfig(initId)
  }
})

onUnmounted(() => {
  window.removeEventListener('keydown', onKeydown)
  window.removeEventListener('beforeunload', onBeforeUnload)
})
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div v-if="config" class="md-tabs">
        <button
          v-for="k in networkKinds"
          :key="k"
          type="button"
          class="md-tab"
          :class="activeTab === k && 'md-tab-active'"
          @click="activeTab = k"
        >
          {{ networkMeta[k].label }} ({{ config.networks[k].length }})
        </button>
        <button
          type="button"
          class="md-tab"
          :class="activeTab === 'general' && 'md-tab-active'"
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
          <RefreshCw class="w-4 h-4" :class="loading && 'animate-spin'" />
        </button>

        <button
          type="button"
          class="md-btn-sm"
          :class="isDirty ? 'md-btn-filled' : 'md-btn-tonal'"
          :disabled="!selectedBotId || !config || isAnySaving"
          title="保存本实例全部变更并增量重载变更节点 (Ctrl+S)"
          @click="saveConfig"
        >
          <Save class="w-4 h-4" />
          <span>{{ saving ? '保存中...' : '保存全部' }}</span>
        </button>
      </div>
    </div>

    <div v-if="!config" class="md-pane p-10 text-center md-caption">
      请先在「实例」页面创建机器人实例
    </div>

    <div v-else-if="activeTab !== 'general'" class="space-y-3">
      <div class="flex items-center justify-between px-1">
        <span class="md-caption">{{ networkMeta[activeTab].desc }}</span>
        <button type="button" class="md-btn-tonal md-btn-sm" @click="addNode(activeTab)">
          <Plus class="w-4 h-4" />
          <span>新增</span>
        </button>
      </div>

      <div v-if="activeList.length === 0" class="md-pane p-8 text-center md-caption">
        {{ networkMeta[activeTab].empty }}
      </div>

      <div v-else class="md-list">
        <GatewayNodeCard
          v-for="(item, idx) in activeList"
          :key="draftUids[activeTab][idx]"
          v-model:enabled="item.enabled"
          :name="item.name"
          :role-badge="'role' in item ? item.role : undefined"
          :endpoint="formatEndpoint(item)"
          :runtime-status="findRuntimeStatus(activeTab, item.name)"
          :expanded="Boolean(expandedKeys[draftUids[activeTab][idx]!])"
          :is-new="isNodeNew(activeTab, idx)"
          :dirty="isNodeDirty(activeTab, idx)"
          :saving="savingNodeUid === draftUids[activeTab][idx]"
          :disabled-save="isAnySaving && savingNodeUid !== draftUids[activeTab][idx]"
          @toggle="
            expandedKeys[draftUids[activeTab][idx]!] = !expandedKeys[draftUids[activeTab][idx]!]
          "
          @save="saveSingleNode(activeTab, idx)"
          @remove="removeNode(activeTab, idx)"
        >
          <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2.5">
            <div class="space-y-1">
              <label class="md-caption block">名称</label>
              <input v-model="item.name" type="text" class="md-field md-field-sm font-mono" />
            </div>

            <template v-if="'host' in item">
              <div class="space-y-1">
                <label class="md-caption block">监听地址</label>
                <input v-model="item.host" type="text" class="md-field md-field-sm font-mono" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">端口</label>
                <MdNumberField v-model="item.port" :min="1" :max="65535" size="sm" />
              </div>
              <div class="space-y-1">
                <label class="md-caption block">路径</label>
                <input v-model="item.path" type="text" class="md-field md-field-sm font-mono" />
              </div>
            </template>

            <div v-if="'url' in item" class="space-y-1 sm:col-span-2">
              <label class="md-caption block">
                {{ activeTab === 'httpClients' ? 'Webhook URL' : '远端 WS URL' }}
              </label>
              <input v-model="item.url" type="text" class="md-field md-field-sm font-mono" />
            </div>

            <div v-if="'timeoutMs' in item" class="space-y-1">
              <label class="md-caption block">超时 (ms)</label>
              <MdNumberField v-model="item.timeoutMs" :min="500" :step="500" size="sm" />
            </div>

            <div v-if="'reconnectIntervalMs' in item" class="space-y-1">
              <label class="md-caption block">重连间隔 (ms)</label>
              <MdNumberField v-model="item.reconnectIntervalMs" :min="1000" :step="500" size="sm" />
            </div>

            <div v-if="'role' in item" class="space-y-1">
              <label class="md-caption block">角色</label>
              <MdSelect v-model="item.role" :options="wsRoleOptions" size="sm" />
            </div>

            <div class="space-y-1">
              <label class="md-caption block">消息格式</label>
              <MdSelect v-model="item.messageFormat" :options="messageFormatOptions" size="sm" />
            </div>

            <div v-if="'maxPayloadBytes' in item" class="space-y-1">
              <label class="md-caption block">最大负载 (Bytes)</label>
              <MdNumberField v-model="item.maxPayloadBytes" :min="1024" :step="1048576" size="sm" />
            </div>

            <div
              class="space-y-1"
              :class="
                activeTab === 'httpClients'
                  ? 'sm:col-span-3'
                  : activeTab === 'httpServers'
                    ? 'sm:col-span-2'
                    : ''
              "
            >
              <label class="md-caption block">
                {{ activeTab === 'httpClients' ? 'Secret / Access Token（可选）' : 'Access Token（可选）' }}
              </label>
              <MdPasswordField
                v-model="item.accessToken"
                size="sm"
                mono
                :placeholder="activeTab === 'httpClients' ? '留空不签名' : '留空不鉴权'"
              />
            </div>
          </div>

          <div class="flex flex-wrap items-center gap-5 pt-1">
            <template v-if="'enableSse' in item">
              <label class="inline-flex items-center gap-2 cursor-pointer">
                <input v-model="item.enableSse" type="checkbox" class="md-switch" />
                <span class="md-label">启用 SSE (/_events)</span>
              </label>
              <label class="inline-flex items-center gap-2 cursor-pointer">
                <input v-model="item.enableWebSocket" type="checkbox" class="md-switch" />
                <span class="md-label">同端口 WS 升级</span>
              </label>
            </template>
            <label class="inline-flex items-center gap-2 cursor-pointer">
              <input v-model="item.reportSelfMessage" type="checkbox" class="md-switch" />
              <span class="md-label">上报自身消息</span>
            </label>
          </div>
        </GatewayNodeCard>
      </div>
    </div>

    <div v-else class="space-y-3">
      <div class="flex items-center justify-between px-1">
        <span class="md-caption">修改通用策略仅保存本实例规则，不会中断任何运行中的网关连接</span>
        <button
          type="button"
          class="md-btn-sm"
          :class="isGeneralDirty ? 'md-btn-filled' : 'md-btn-tonal'"
          :disabled="isAnySaving"
          @click="saveGeneralPolicy"
        >
          <Save class="w-3.5 h-3.5" />
          <span>{{ savingGeneral ? '保存中...' : '保存通用策略' }}</span>
        </button>
      </div>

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
          <MdNumberField v-model="config.statusCommand.cooldownSeconds" :min="0" :step="1" size="sm" />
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
        <button type="button" class="md-btn-text" :disabled="saving" @click="unsavedPrompt = null">
          取消
        </button>
        <button type="button" class="md-btn-danger" :disabled="saving" @click="resolveUnsaved(false)">
          放弃更改
        </button>
        <button type="button" class="md-btn-filled" :disabled="saving" @click="resolveUnsaved(true)">
          {{ saving ? '保存中...' : '保存并继续' }}
        </button>
      </div>
    </MdDialog>
  </div>
</template>
