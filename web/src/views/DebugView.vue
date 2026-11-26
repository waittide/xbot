<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import {
  BookOpen,
  Layers,
  Play,
  Radio,
  Search,
  Send,
  Sparkles,
  Trash2,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import { connectSse, type SseSubscription } from '../api/sse'
import type { ActionMeta, OneBotSegment } from '../api/types'
import JsonTree from '../components/JsonTree.vue'
import MessageBuilder from '../components/MessageBuilder.vue'
import {
  appStore,
  pushToast,
  refreshAccountsAndConnections,
} from '../stores/app'

interface WireItem {
  seq: number
  time: string
  kind: 'event' | 'action'
  botId: string
  summary: string
  payload: unknown
}

const route = useRoute()

const selectedBotId = ref('')
const activeTab = ref<'tester' | 'composer' | 'wiretap' | 'catalog'>('tester')

const actions = ref<ActionMeta[]>([])
const actionSearch = ref('')
const selectedCategory = ref('all')
const activeActionName = ref('get_login_info')
const rawJsonMode = ref(false)
const rawJsonText = ref('{}')
const paramValues = reactive<Record<string, unknown>>({})
const invoking = ref(false)
const invokeResult = ref<unknown>(null)

// Inbound simulator state
const simForm = reactive({
  messageType: 'group' as 'group' | 'private',
  groupId: 888001,
  senderId: 20001,
  senderName: 'Alice',
  text: '#xbot',
})
const simulating = ref(false)

// Visual composer state
const composerTargetType = ref<'group' | 'private'>('group')
const composerTargetId = ref('888001')
const segments = ref<OneBotSegment[]>([
  { type: 'text', data: { text: '你好，这是来自 XBot 可视化消息构建器的测试消息！' } },
])
const sendingComposer = ref(false)

// Wiretap stream
const wireFrames = ref<WireItem[]>([])
const wireKindFilter = ref<'all' | 'event' | 'action'>('all')
const wireBotFilter = ref<'selected' | 'all'>('selected')
let wireSeq = 1
let debugSub: SseSubscription | null = null

const categories = computed(() => {
  const set = new Set<string>()
  for (const a of actions.value) set.add(a.category)
  return Array.from(set)
})

const filteredActions = computed(() => {
  const kw = actionSearch.value.trim().toLowerCase()
  return actions.value.filter((a) => {
    if (selectedCategory.value !== 'all' && a.category !== selectedCategory.value) {
      return false
    }
    if (
      kw &&
      !a.name.toLowerCase().includes(kw) &&
      !a.summary.toLowerCase().includes(kw) &&
      !a.aliases.some((al) => al.toLowerCase().includes(kw))
    ) {
      return false
    }
    return true
  })
})

const currentAction = computed<ActionMeta | undefined>(() =>
  actions.value.find((a) => a.name === activeActionName.value),
)

const cqPreview = computed(() =>
  segments.value
    .map((seg) => {
      if (seg.type === 'text') {
        return String(seg.data.text ?? '')
          .replace(/&/g, '&amp;')
          .replace(/\[/g, '&#91;')
          .replace(/\]/g, '&#93;')
      }
      const pairs = Object.entries(seg.data)
        .map(([k, v]) => {
          const escaped = String(v ?? '')
            .replace(/&/g, '&amp;')
            .replace(/\[/g, '&#91;')
            .replace(/\]/g, '&#93;')
            .replace(/,/g, '&#44;')
          return `${k}=${escaped}`
        })
        .join(',')
      return pairs ? `[CQ:${seg.type},${pairs}]` : `[CQ:${seg.type}]`
    })
    .join(''),
)

const filteredWireFrames = computed(() =>
  wireFrames.value.filter((w) => {
    if (
      wireBotFilter.value === 'selected' &&
      selectedBotId.value &&
      w.botId !== selectedBotId.value
    ) {
      return false
    }
    if (wireKindFilter.value !== 'all' && w.kind !== wireKindFilter.value) return false
    return true
  }),
)

function isNumericParamType(type: string): boolean {
  return (
    type === 'uint' ||
    type === 'int' ||
    type === 'messageId' ||
    type === 'int64' ||
    type === 'int32'
  )
}

function isStructuredParamType(type: string): boolean {
  return type === 'message' || type === 'json'
}

function defaultBoolParam(name: string): boolean {
  return (
    name === 'approve' ||
    name === 'set' ||
    name === 'enable' ||
    name === 'reverse_order'
  )
}

function collectFormParams(meta = currentAction.value): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  if (!meta) return out

  for (const p of meta.params) {
    const val = paramValues[p.name]
    if (p.type === 'bool') {
      out[p.name] = Boolean(val)
      continue
    }
    const str = String(val ?? '').trim()
    if (!str) continue
    if (isNumericParamType(p.type)) {
      const n = Number.parseInt(str, 10)
      out[p.name] = Number.isFinite(n) ? n : str
    } else if (
      isStructuredParamType(p.type) &&
      (p.type === 'json' || str.startsWith('[') || str.startsWith('{'))
    ) {
      try {
        out[p.name] = JSON.parse(str)
      } catch {
        out[p.name] = str
      }
    } else {
      out[p.name] = str
    }
  }
  return out
}

function applyRawJsonToForm(rawText: string, meta = currentAction.value): boolean {
  let parsed: unknown
  try {
    parsed = JSON.parse(rawText || '{}')
  } catch {
    return false
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return false
  }
  const record = parsed as Record<string, unknown>
  if (!meta) return true

  for (const p of meta.params) {
    if (
      Object.prototype.hasOwnProperty.call(record, p.name) &&
      record[p.name] !== undefined &&
      record[p.name] !== null
    ) {
      const v = record[p.name]
      if (p.type === 'bool') {
        if (typeof v === 'boolean') {
          paramValues[p.name] = v
        } else if (typeof v === 'number') {
          paramValues[p.name] = v !== 0
        } else {
          const lower = String(v).trim().toLowerCase()
          paramValues[p.name] =
            lower === 'true' || lower === '1' || lower === 'yes' || lower === 'on'
        }
      } else if (typeof v === 'object') {
        paramValues[p.name] = JSON.stringify(v)
      } else {
        paramValues[p.name] = String(v)
      }
    } else {
      paramValues[p.name] = p.type === 'bool' ? defaultBoolParam(p.name) : ''
    }
  }
  return true
}

function toggleRawJsonMode(ev: Event) {
  const input = ev.target as HTMLInputElement
  const next = input.checked
  if (next) {
    rawJsonText.value = JSON.stringify(collectFormParams(), null, 2)
    rawJsonMode.value = true
  } else {
    if (!applyRawJsonToForm(rawJsonText.value)) {
      input.checked = true
      pushToast('原始 JSON 格式有误（需为合法 JSON 对象），请修正后再切回表单模式', 'error')
      return
    }
    rawJsonMode.value = false
  }
}

function resetActionParams(meta?: ActionMeta) {
  for (const k of Object.keys(paramValues)) {
    delete paramValues[k]
  }
  if (!meta) {
    rawJsonText.value = '{}'
    return
  }
  for (const p of meta.params) {
    if (p.type === 'bool') {
      paramValues[p.name] = defaultBoolParam(p.name)
    } else if (p.name === 'group_id') {
      paramValues[p.name] = '888001'
    } else if (p.name === 'user_id') {
      paramValues[p.name] = '20001'
    } else if (p.name === 'message') {
      paramValues[p.name] = '你好，XBot！'
    } else {
      paramValues[p.name] = ''
    }
  }
  rawJsonText.value = JSON.stringify(collectFormParams(meta), null, 2)
}

watch(currentAction, (meta) => {
  resetActionParams(meta)
})

function selectActionForTest(name: string) {
  activeActionName.value = name
  activeTab.value = 'tester'
}

function buildParamsObject(): Record<string, unknown> {
  if (rawJsonMode.value) {
    const parsed = JSON.parse(rawJsonText.value || '{}') as unknown
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
      throw new Error('请求参数必须为 JSON 对象')
    }
    return parsed as Record<string, unknown>
  }
  return collectFormParams()
}

async function invokeSelectedAction() {
  if (!selectedBotId.value) {
    pushToast('请先选择一个机器人实例', 'error')
    return
  }
  let params: Record<string, unknown>
  try {
    params = buildParamsObject()
  } catch (e) {
    pushToast(e instanceof Error ? e.message : 'JSON 参数格式有误', 'error')
    return
  }

  invoking.value = true
  try {
    const res = await apiFetch('/api/debug/invoke', {
      method: 'POST',
      body: JSON.stringify({
        bot_id: selectedBotId.value,
        action: activeActionName.value,
        params,
      }),
    })
    invokeResult.value = res
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '调用动作失败', 'error')
  } finally {
    invoking.value = false
  }
}

async function sendFromComposer() {
  if (!selectedBotId.value) {
    pushToast('请先选择一个机器人实例', 'error')
    return
  }
  const targetNum = Number.parseInt(composerTargetId.value.trim(), 10)
  if (!Number.isFinite(targetNum) || targetNum <= 0) {
    pushToast('请输入有效的群号或用户 ID', 'error')
    return
  }
  sendingComposer.value = true
  try {
    const action =
      composerTargetType.value === 'group' ? 'send_group_msg' : 'send_private_msg'
    const params =
      composerTargetType.value === 'group'
        ? { group_id: targetNum, message: segments.value }
        : { user_id: targetNum, message: segments.value }
    const res = await apiFetch('/api/debug/invoke', {
      method: 'POST',
      body: JSON.stringify({
        bot_id: selectedBotId.value,
        action,
        params,
      }),
    })
    invokeResult.value = res
    pushToast('已通过 OneBot v11 引擎投递消息段', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '发送消息段失败', 'error')
  } finally {
    sendingComposer.value = false
  }
}

async function triggerSimulateInbound() {
  if (!selectedBotId.value) {
    pushToast('请先选择一个在线实例', 'error')
    return
  }
  simulating.value = true
  try {
    await apiFetch('/api/debug/simulate-event', {
      method: 'POST',
      body: JSON.stringify({
        botId: selectedBotId.value,
        messageType: simForm.messageType,
        groupId: simForm.messageType === 'group' ? simForm.groupId : undefined,
        senderId: simForm.senderId,
        senderName: simForm.senderName,
        text: simForm.text,
      }),
    })
    pushToast('已注入模拟入站消息，可在「实时抓包」查看完整事件流', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '注入模拟事件失败', 'error')
  } finally {
    simulating.value = false
  }
}

onMounted(async () => {
  await refreshAccountsAndConnections()
  const queryId = typeof route.query.botId === 'string' ? route.query.botId : ''
  if (queryId && appStore.accounts.some((a) => a.botId === queryId)) {
    selectedBotId.value = queryId
  } else if (appStore.accounts[0]) {
    selectedBotId.value = appStore.accounts[0].botId
  }

  try {
    const res = await apiFetch<{ actions: ActionMeta[] }>('/api/debug/actions')
    actions.value = res.actions || []
    if (appStore.selectedDebugAction) {
      activeActionName.value = appStore.selectedDebugAction
      appStore.selectedDebugAction = ''
    }
    resetActionParams(currentAction.value)
  } catch {
    // ignore
  }

  debugSub = connectSse('/api/debug/stream', (raw) => {
    const obj = raw as {
      kind?: string
      bot_id?: string
      botId?: string
      action?: string
      ms?: number
      event?: Record<string, unknown>
    }
    if (obj.kind !== 'event' && obj.kind !== 'action') return
    const botId = obj.bot_id || obj.botId || '-'
    const time = new Date().toTimeString().slice(0, 8)
    const summary =
      obj.kind === 'action'
        ? `${obj.action} (${obj.ms ?? 0}ms)`
        : `${String(obj.event?.post_type ?? 'event')} · ${String(obj.event?.raw_message ?? obj.event?.meta_event_type ?? '')}`
    wireFrames.value.unshift({
      seq: wireSeq++,
      time,
      kind: obj.kind,
      botId,
      summary,
      payload: raw,
    })
    if (wireFrames.value.length > 200) {
      wireFrames.value.length = 200
    }
  })
})

onUnmounted(() => {
  debugSub?.close()
})
</script>

<template>
  <div class="space-y-5">
    <!-- Top Instance Selector & Inbound Simulator -->
    <div class="md-card-elevated p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex items-center gap-2.5">
          <span class="md-label-large text-md-on-surface-variant">调试实例</span>
          <select v-model="selectedBotId" class="md-select !w-auto min-w-56 font-mono">
            <option v-if="appStore.accounts.length === 0" value="">暂无实例</option>
            <option
              v-for="acc in appStore.accounts"
              :key="acc.botId"
              :value="acc.botId"
            >
              {{ acc.nickname }} (#{{ acc.botId }} · {{ acc.protocol }})
            </option>
          </select>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <span class="md-label-medium text-md-primary flex items-center gap-1">
            <Sparkles class="w-3.5 h-3.5" />
            模拟入站事件
          </span>
          <select v-model="simForm.messageType" class="md-select !w-auto !py-1.5">
            <option value="group">群聊 group</option>
            <option value="private">私聊 private</option>
          </select>
          <input
            v-model="simForm.text"
            type="text"
            placeholder="消息内容，例如 #xbot"
            class="md-input !w-44 !py-1.5 font-mono"
          />
          <button
            type="button"
            class="md-btn-tonal !h-9 !px-4"
            :disabled="!selectedBotId || simulating"
            @click="triggerSimulateInbound"
          >
            <Send class="w-3.5 h-3.5" />
            <span>注入事件</span>
          </button>
        </div>
      </div>
    </div>

    <!-- MD3 Primary Tabs -->
    <div class="md-tabs-bar">
      <button
        type="button"
        class="md-tab-btn"
        :class="activeTab === 'tester' ? 'md-tab-btn-active' : ''"
        @click="activeTab = 'tester'"
      >
        <Play class="w-4 h-4" />
        <span>动作测试台</span>
      </button>
      <button
        type="button"
        class="md-tab-btn"
        :class="activeTab === 'composer' ? 'md-tab-btn-active' : ''"
        @click="activeTab = 'composer'"
      >
        <Layers class="w-4 h-4" />
        <span>可视化消息构建器</span>
      </button>
      <button
        type="button"
        class="md-tab-btn"
        :class="activeTab === 'wiretap' ? 'md-tab-btn-active' : ''"
        @click="activeTab = 'wiretap'"
      >
        <Radio class="w-4 h-4" />
        <span>实时抓包 ({{ filteredWireFrames.length }})</span>
      </button>
      <button
        type="button"
        class="md-tab-btn"
        :class="activeTab === 'catalog' ? 'md-tab-btn-active' : ''"
        @click="activeTab = 'catalog'"
      >
        <BookOpen class="w-4 h-4" />
        <span>OneBot API 字典 ({{ actions.length }})</span>
      </button>
    </div>

    <!-- Tab 1: Action Tester -->
    <div v-if="activeTab === 'tester'" class="grid grid-cols-1 lg:grid-cols-12 gap-5">
      <div class="lg:col-span-4 md-card-outlined p-4 space-y-3 max-h-[640px] flex flex-col">
        <div class="relative">
          <Search
            class="w-4 h-4 text-md-on-surface-variant absolute left-3 top-1/2 -translate-y-1/2"
          />
          <input
            v-model="actionSearch"
            type="text"
            placeholder="搜索动作名称或说明..."
            class="md-input !pl-9 !py-1.5"
          />
        </div>

        <div class="flex flex-wrap gap-1.5">
          <button
            type="button"
            class="md-chip !h-7 !px-2.5 !text-xs"
            :class="selectedCategory === 'all' ? 'md-chip-selected' : ''"
            @click="selectedCategory = 'all'"
          >
            全部
          </button>
          <button
            v-for="cat in categories"
            :key="cat"
            type="button"
            class="md-chip !h-7 !px-2.5 !text-xs"
            :class="selectedCategory === cat ? 'md-chip-selected' : ''"
            @click="selectedCategory = cat"
          >
            {{ cat }}
          </button>
        </div>

        <div class="flex-1 overflow-y-auto space-y-1 pr-1">
          <button
            v-for="act in filteredActions"
            :key="act.name"
            type="button"
            class="w-full text-left px-3 py-2.5 rounded-xl transition cursor-pointer"
            :class="
              activeActionName === act.name
                ? 'bg-md-secondary-container text-md-on-secondary-container'
                : 'hover:bg-md-surface-container'
            "
            @click="activeActionName = act.name"
          >
            <div class="font-mono text-xs font-medium truncate">{{ act.name }}</div>
            <div class="md-body-small text-md-on-surface-variant truncate">
              {{ act.summary }}
            </div>
          </button>
        </div>
      </div>

      <div class="lg:col-span-8 space-y-4">
        <div v-if="currentAction" class="md-card-outlined p-5 space-y-4">
          <div class="flex flex-wrap items-start justify-between gap-3">
            <div>
              <div class="flex items-center gap-2">
                <h3 class="md-title-large font-mono">{{ currentAction.name }}</h3>
                <span
                  class="px-2.5 py-0.5 rounded-full bg-md-primary-container text-md-on-primary-container md-label-small"
                >
                  {{ currentAction.category }}
                </span>
              </div>
              <p class="md-body-small text-md-on-surface-variant mt-1">
                {{ currentAction.summary }} · 返回：{{ currentAction.returns }}
              </p>
            </div>

            <label class="inline-flex items-center gap-2 md-label-medium">
              <span>原始 JSON 模式</span>
              <input
                :checked="rawJsonMode"
                type="checkbox"
                class="md-switch"
                @change="toggleRawJsonMode"
              />
            </label>
          </div>

          <div v-if="rawJsonMode">
            <textarea
              v-model="rawJsonText"
              rows="6"
              class="md-textarea font-mono !text-xs"
            />
          </div>

          <div
            v-else-if="currentAction.params.length === 0"
            class="md-body-small text-md-on-surface-variant py-3"
          >
            该动作无需请求参数，可直接执行调用。
          </div>

          <div v-else class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div
              v-for="p in currentAction.params"
              :key="p.name"
              class="space-y-1"
              :class="isStructuredParamType(p.type) ? 'sm:col-span-2' : ''"
            >
              <label class="md-label-medium flex items-center justify-between">
                <span class="font-mono">
                  {{ p.name }}
                  <span v-if="p.required" class="text-md-error">*</span>
                </span>
                <span class="text-md-on-surface-variant font-mono">{{ p.type }}</span>
              </label>

              <label
                v-if="p.type === 'bool'"
                class="flex items-center justify-between p-2.5 rounded-xl bg-md-surface-container"
              >
                <span class="md-body-small text-md-on-surface-variant">{{ p.desc }}</span>
                <input v-model="paramValues[p.name]" type="checkbox" class="md-switch" />
              </label>

              <input
                v-else
                v-model="paramValues[p.name]"
                type="text"
                :inputmode="isNumericParamType(p.type) ? 'numeric' : undefined"
                :placeholder="p.desc"
                class="md-input font-mono !text-xs"
              />
            </div>
          </div>

          <div class="flex justify-end">
            <button
              type="button"
              class="md-btn-filled"
              :disabled="invoking || !selectedBotId"
              @click="invokeSelectedAction"
            >
              <Play class="w-4 h-4" />
              <span>{{ invoking ? '调用中...' : '执行 OneBot 动作' }}</span>
            </button>
          </div>
        </div>

        <div v-if="invokeResult !== null" class="space-y-2">
          <div class="md-label-large">动作返回报文 (ApiResponse)</div>
          <JsonTree :value="invokeResult" />
        </div>
      </div>
    </div>

    <!-- Tab 2: Visual Message Composer -->
    <div v-else-if="activeTab === 'composer'" class="grid grid-cols-1 lg:grid-cols-12 gap-5">
      <div class="lg:col-span-7 md-card-outlined p-5 space-y-4">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <h3 class="md-title-medium">OneBot v11 消息段编排</h3>
          <div class="flex items-center gap-2">
            <select v-model="composerTargetType" class="md-select !w-auto !py-1.5">
              <option value="group">发送至群聊</option>
              <option value="private">发送至私聊</option>
            </select>
            <input
              v-model="composerTargetId"
              type="text"
              placeholder="目标群号或用户 ID"
              class="md-input !w-36 !py-1.5 font-mono"
            />
            <button
              type="button"
              class="md-btn-filled !h-9"
              :disabled="sendingComposer || !selectedBotId"
              @click="sendFromComposer"
            >
              <Send class="w-4 h-4" />
              <span>发送</span>
            </button>
          </div>
        </div>

        <MessageBuilder v-model="segments" />
      </div>

      <div class="lg:col-span-5 space-y-4">
        <div class="md-card-outlined p-4 space-y-2">
          <div class="md-label-large">等效 CQ 码预览</div>
          <pre
            class="p-3 rounded-xl bg-md-surface-container font-mono text-xs whitespace-pre-wrap break-all"
          >{{ cqPreview || '(空)' }}</pre>
        </div>
        <div class="space-y-2">
          <div class="md-label-large">Array 消息段 JSON</div>
          <JsonTree :value="segments" max-height="280px" />
        </div>
      </div>
    </div>

    <!-- Tab 3: Live Wiretap -->
    <div v-else-if="activeTab === 'wiretap'" class="space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex flex-wrap items-center gap-2.5">
          <div class="md-segmented">
            <button
              type="button"
              class="md-segmented-item"
              :class="wireBotFilter === 'selected' ? 'md-segmented-active' : ''"
              @click="wireBotFilter = 'selected'"
            >
              当前实例{{ selectedBotId ? ` (#${selectedBotId})` : '' }}
            </button>
            <button
              type="button"
              class="md-segmented-item"
              :class="wireBotFilter === 'all' ? 'md-segmented-active' : ''"
              @click="wireBotFilter = 'all'"
            >
              全部实例
            </button>
          </div>

          <div class="md-segmented">
            <button
              type="button"
              class="md-segmented-item"
              :class="wireKindFilter === 'all' ? 'md-segmented-active' : ''"
              @click="wireKindFilter = 'all'"
            >
              全部报文
            </button>
            <button
              type="button"
              class="md-segmented-item"
              :class="wireKindFilter === 'event' ? 'md-segmented-active' : ''"
              @click="wireKindFilter = 'event'"
            >
              Event 事件
            </button>
            <button
              type="button"
              class="md-segmented-item"
              :class="wireKindFilter === 'action' ? 'md-segmented-active' : ''"
              @click="wireKindFilter = 'action'"
            >
              Action 调用
            </button>
          </div>
        </div>

        <button
          type="button"
          class="md-btn-text"
          @click="wireFrames = []"
        >
          <Trash2 class="w-4 h-4" />
          <span>清空抓包</span>
        </button>
      </div>

      <div
        v-if="filteredWireFrames.length === 0"
        class="md-card-tonal p-10 text-center md-body-medium text-md-on-surface-variant"
      >
        正在监听实时信令流... 点击顶部「注入事件」或执行任意动作即可捕获完整报文。
      </div>

      <div v-else class="space-y-3">
        <details
          v-for="frame in filteredWireFrames"
          :key="frame.seq"
          class="md-card-outlined p-4 group"
        >
          <summary class="flex items-center justify-between gap-3 cursor-pointer list-none">
            <div class="flex items-center gap-2.5 min-w-0">
              <span class="font-mono text-xs text-md-on-surface-variant tabular-nums">
                {{ frame.time }}
              </span>
              <span
                class="px-2.5 py-0.5 rounded-full md-label-small font-mono uppercase"
                :class="
                  frame.kind === 'event'
                    ? 'bg-md-primary-container text-md-on-primary-container'
                    : 'bg-md-tertiary-container text-md-on-tertiary-container'
                "
              >
                {{ frame.kind }}
              </span>
              <span class="font-mono text-xs text-md-primary">#{{ frame.botId }}</span>
              <span class="md-body-small truncate">{{ frame.summary }}</span>
            </div>
            <span class="md-label-small text-md-on-surface-variant shrink-0">展开 JSON</span>
          </summary>
          <div class="pt-3">
            <JsonTree :value="frame.payload" max-height="300px" />
          </div>
        </details>
      </div>
    </div>

    <!-- Tab 4: Action Catalog -->
    <div v-else class="grid grid-cols-1 md:grid-cols-2 gap-4">
      <div
        v-for="act in actions"
        :key="act.name"
        class="md-card-outlined p-4 flex flex-col justify-between gap-3"
      >
        <div class="space-y-1.5">
          <div class="flex items-center justify-between gap-2">
            <span class="font-mono md-title-small text-md-primary">{{ act.name }}</span>
            <span class="px-2 py-0.5 rounded-md bg-md-surface-container md-label-small">
              {{ act.category }}
            </span>
          </div>
          <p class="md-body-small text-md-on-surface-variant">{{ act.summary }}</p>
          <div v-if="act.aliases.length > 0" class="md-label-small font-mono text-md-on-surface-variant">
            别名：{{ act.aliases.join(', ') }}
          </div>
        </div>

        <div class="flex items-center justify-between pt-2 border-t border-md-outline-variant/40">
          <span class="md-label-small text-md-on-surface-variant">
            参数 {{ act.params.length }} 个 · 返回 {{ act.returns }}
          </span>
          <button
            type="button"
            class="md-btn-text !h-8 !px-3"
            @click="selectActionForTest(act.name)"
          >
            去测试台调用
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
