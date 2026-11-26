<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import {
  ChevronDown,
  ChevronUp,
  Play,
  Search,
  Send,
  Sparkles,
  Trash2,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import { connectSse, type SseSubscription } from '../api/sse'
import type { ActionMeta, OneBotSegment } from '../api/types'
import JsonTree from '../components/JsonTree.vue'
import MdSelect, { type SelectOption } from '../components/MdSelect.vue'
import MessageBuilder from '../components/MessageBuilder.vue'
import LogsView from './LogsView.vue'
import {
  appStore,
  ensureAccountsLoaded,
  pushToast,
} from '../stores/app'
import { formatBotOptionLabel } from '../utils/format'

interface WireItem {
  seq: number
  time: string
  kind: 'event' | 'action'
  botId: string
  summary: string
  payload: unknown
}

type DebugTab = 'tester' | 'composer' | 'wiretap' | 'logs'

const route = useRoute()
const router = useRouter()

const selectedBotId = ref('')
const activeTab = ref<DebugTab>('tester')

const actions = ref<ActionMeta[]>([])
const actionSearch = ref('')
const selectedCategory = ref('all')
const activeActionName = ref('get_login_info')
const rawJsonMode = ref(false)
const rawJsonText = ref('{}')
const paramValues = reactive<Record<string, unknown>>({})
const invoking = ref(false)
const invokeResult = ref<unknown>(null)

// Inbound simulator state (contextual inside Wiretap)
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
  { type: 'text', data: { text: '你好，XBot！' } },
])
const sendingComposer = ref(false)

// Wiretap stream
const wireFrames = ref<WireItem[]>([])
const expandedWireSeqs = reactive<Record<number, boolean>>({})
const wireKindFilter = ref<'all' | 'event' | 'action'>('all')
const wireBotFilter = ref<'selected' | 'all'>('selected')
let wireSeq = 1
let debugSub: SseSubscription | null = null

const botSelectOptions = computed<SelectOption[]>(() =>
  appStore.accounts.map((acc) => ({
    value: acc.botId,
    label: formatBotOptionLabel(acc),
  })),
)

const composerTargetOptions: SelectOption<'group' | 'private'>[] = [
  { value: 'group', label: '群聊' },
  { value: 'private', label: '私聊' },
]

const simMessageTypeOptions: SelectOption<'group' | 'private'>[] = [
  { value: 'group', label: '模拟群聊' },
  { value: 'private', label: '模拟私聊' },
]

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

function syncTabFromRoute() {
  const t = route.query.tab
  if (t === 'tester' || t === 'composer' || t === 'wiretap' || t === 'logs') {
    activeTab.value = t
  }
}

function switchTab(next: DebugTab) {
  activeTab.value = next
  const nextQuery = { ...route.query }
  if (next === 'tester') {
    delete nextQuery.tab
  } else {
    nextQuery.tab = next
  }
  void router.replace({ path: route.path, query: nextQuery })
}

watch(
  () => route.query.tab,
  () => syncTabFromRoute(),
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
      pushToast('JSON 格式有误，请修正后再切回表单模式', 'error')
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
    pushToast('请先选择实例', 'error')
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
    invokeResult.value = await apiFetch('/api/debug/invoke', {
      method: 'POST',
      body: JSON.stringify({
        bot_id: selectedBotId.value,
        action: activeActionName.value,
        params,
      }),
    })
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '调用动作失败', 'error')
  } finally {
    invoking.value = false
  }
}

async function sendFromComposer() {
  if (!selectedBotId.value) {
    pushToast('请先选择实例', 'error')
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
    invokeResult.value = await apiFetch('/api/debug/invoke', {
      method: 'POST',
      body: JSON.stringify({
        bot_id: selectedBotId.value,
        action,
        params,
      }),
    })
    pushToast('消息段已发送', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '发送失败', 'error')
  } finally {
    sendingComposer.value = false
  }
}

async function triggerSimulateInbound() {
  if (!selectedBotId.value) {
    pushToast('请先选择在线实例', 'error')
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
    pushToast('已注入模拟入站事件', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '注入模拟事件失败', 'error')
  } finally {
    simulating.value = false
  }
}

onMounted(async () => {
  syncTabFromRoute()
  await ensureAccountsLoaded()
  const queryId = typeof route.query.botId === 'string' ? route.query.botId : ''
  if (queryId && appStore.accounts.some((a) => a.botId === queryId)) {
    selectedBotId.value = queryId
  } else if (appStore.accounts[0]) {
    selectedBotId.value = appStore.accounts[0].botId
  }

  try {
    const res = await apiFetch<{ actions: ActionMeta[] }>('/api/debug/actions')
    actions.value = res.actions || []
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
  <div class="space-y-4">
    <!-- Single Unified Header: Primary Tabs + Target Bot Selector -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="md-tabs">
        <button
          type="button"
          class="md-tab"
          :class="activeTab === 'tester' ? 'md-tab-active' : ''"
          @click="switchTab('tester')"
        >
          动作测试
        </button>
        <button
          type="button"
          class="md-tab"
          :class="activeTab === 'composer' ? 'md-tab-active' : ''"
          @click="switchTab('composer')"
        >
          消息构建
        </button>
        <button
          type="button"
          class="md-tab"
          :class="activeTab === 'wiretap' ? 'md-tab-active' : ''"
          @click="switchTab('wiretap')"
        >
          实时抓包 ({{ filteredWireFrames.length }})
        </button>
        <button
          type="button"
          class="md-tab"
          :class="activeTab === 'logs' ? 'md-tab-active' : ''"
          @click="switchTab('logs')"
        >
          实时日志
        </button>
      </div>

      <MdSelect
        v-if="activeTab !== 'logs'"
        v-model="selectedBotId"
        :options="botSelectOptions"
        placeholder="暂无实例"
        size="sm"
        mono
        :disabled="appStore.accounts.length === 0"
        class="w-auto min-w-56"
      />
    </div>

    <!-- Tab 1: Action Tester -->
    <div v-if="activeTab === 'tester'" class="grid grid-cols-1 lg:grid-cols-12 gap-4 items-start">
      <div class="lg:col-span-4 md-pane p-3.5 space-y-3 max-h-[calc(100dvh-10.5rem)] flex flex-col">
        <div class="relative">
          <Search
            class="w-4 h-4 text-md-on-surface-variant absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none"
          />
          <input
            v-model="actionSearch"
            type="text"
            placeholder="搜索 API 或别名..."
            class="md-search"
          />
        </div>

        <div class="flex flex-wrap gap-1.5">
          <button
            type="button"
            class="md-chip"
            :class="selectedCategory === 'all' ? 'md-chip-active' : ''"
            @click="selectedCategory = 'all'"
          >
            全部 ({{ actions.length }})
          </button>
          <button
            v-for="cat in categories"
            :key="cat"
            type="button"
            class="md-chip"
            :class="selectedCategory === cat ? 'md-chip-active' : ''"
            @click="selectedCategory = cat"
          >
            {{ cat }}
          </button>
        </div>

        <div class="flex-1 overflow-y-auto space-y-0.5 pr-0.5">
          <button
            v-for="act in filteredActions"
            :key="act.name"
            type="button"
            class="w-full text-left px-3 py-2 rounded-xl transition cursor-pointer"
            :class="
              activeActionName === act.name
                ? 'bg-md-secondary-container text-md-on-secondary-container'
                : 'hover:bg-md-on-surface/5'
            "
            @click="activeActionName = act.name"
          >
            <div class="font-mono text-xs font-medium truncate">{{ act.name }}</div>
            <div class="md-caption truncate">{{ act.summary }}</div>
          </button>
        </div>
      </div>

      <div class="lg:col-span-8 space-y-4">
        <div v-if="currentAction" class="md-pane p-5 space-y-4">
          <div class="flex flex-wrap items-start justify-between gap-3">
            <div>
              <div class="flex flex-wrap items-center gap-2">
                <h3 class="md-title-lg font-mono">{{ currentAction.name }}</h3>
                <span class="md-badge md-badge-tonal">{{ currentAction.category }}</span>
                <span
                  v-if="currentAction.aliases.length > 0"
                  class="md-caption font-mono"
                >
                  别名: {{ currentAction.aliases.join(', ') }}
                </span>
              </div>
              <p class="md-caption mt-0.5">
                {{ currentAction.summary }} · 返回 {{ currentAction.returns }}
              </p>
            </div>

            <label class="inline-flex items-center gap-2 cursor-pointer">
              <span class="md-label">JSON</span>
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
              class="md-field font-mono text-xs"
            />
          </div>

          <div v-else-if="currentAction.params.length === 0" class="md-caption py-2">
            无需请求参数，可直接执行。
          </div>

          <div v-else class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div
              v-for="p in currentAction.params"
              :key="p.name"
              class="space-y-1"
              :class="isStructuredParamType(p.type) ? 'sm:col-span-2' : ''"
            >
              <label class="md-caption flex items-center justify-between">
                <span class="font-mono text-md-on-surface">
                  {{ p.name }}
                  <span v-if="p.required" class="text-md-error">*</span>
                </span>
                <span class="font-mono">{{ p.type }}</span>
              </label>

              <label
                v-if="p.type === 'bool'"
                class="md-pane-high px-3 py-2 flex items-center justify-between gap-2 cursor-pointer"
              >
                <span class="md-caption">{{ p.desc }}</span>
                <input v-model="paramValues[p.name]" type="checkbox" class="md-switch" />
              </label>

              <input
                v-else
                v-model="paramValues[p.name]"
                type="text"
                :inputmode="isNumericParamType(p.type) ? 'numeric' : undefined"
                :placeholder="p.desc"
                class="md-field md-field-sm font-mono"
              />
            </div>
          </div>

          <div class="flex justify-end">
            <button
              type="button"
              class="md-btn-filled md-btn-sm"
              :disabled="invoking || !selectedBotId"
              @click="invokeSelectedAction"
            >
              <Play class="w-4 h-4" />
              <span>{{ invoking ? '调用中...' : '执行动作' }}</span>
            </button>
          </div>
        </div>

        <div v-if="invokeResult !== null" class="space-y-1.5">
          <div class="md-label px-1">响应报文</div>
          <JsonTree :value="invokeResult" />
        </div>
      </div>
    </div>

    <!-- Tab 2: Visual Message Composer -->
    <div v-else-if="activeTab === 'composer'" class="grid grid-cols-1 lg:grid-cols-12 gap-4 items-start">
      <div class="lg:col-span-7 md-pane p-4.5 space-y-4">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <h3 class="md-title">消息段编排</h3>
          <div class="flex flex-wrap items-center gap-2">
            <MdSelect
              v-model="composerTargetType"
              :options="composerTargetOptions"
              size="sm"
              class="w-auto min-w-24"
            />
            <input
              v-model="composerTargetId"
              type="text"
              placeholder="群号 / 用户 ID"
              class="md-field md-field-sm w-36 font-mono"
            />
            <button
              type="button"
              class="md-btn-filled md-btn-sm"
              :disabled="sendingComposer || !selectedBotId"
              @click="sendFromComposer"
            >
              <Send class="w-3.5 h-3.5" />
              <span>发送</span>
            </button>
          </div>
        </div>

        <MessageBuilder v-model="segments" />
      </div>

      <div class="lg:col-span-5 space-y-4">
        <div class="space-y-1.5">
          <div class="md-label px-1">CQ 码预览</div>
          <pre
            class="md-pane p-3.5 font-mono text-xs whitespace-pre-wrap break-all"
          >{{ cqPreview || '(空)' }}</pre>
        </div>
        <div class="space-y-1.5">
          <div class="md-label px-1">Array JSON</div>
          <JsonTree :value="segments" max-height="280px" />
        </div>
      </div>
    </div>

    <!-- Tab 3: Live Wiretap + Contextual Simulator -->
    <div v-else-if="activeTab === 'wiretap'" class="space-y-3.5">
      <!-- Filter & Inbound Simulator Strip -->
      <div class="flex flex-wrap items-center justify-between gap-2.5">
        <div class="flex flex-wrap items-center gap-2">
          <div class="md-segmented">
            <button
              type="button"
              class="md-segmented-item"
              :class="wireBotFilter === 'selected' ? 'md-segmented-active' : ''"
              @click="wireBotFilter = 'selected'"
            >
              当前实例
            </button>
            <button
              type="button"
              class="md-segmented-item"
              :class="wireBotFilter === 'all' ? 'md-segmented-active' : ''"
              @click="wireBotFilter = 'all'"
            >
              全部
            </button>
          </div>

          <div class="md-segmented">
            <button
              type="button"
              class="md-segmented-item"
              :class="wireKindFilter === 'all' ? 'md-segmented-active' : ''"
              @click="wireKindFilter = 'all'"
            >
              全部
            </button>
            <button
              type="button"
              class="md-segmented-item"
              :class="wireKindFilter === 'event' ? 'md-segmented-active' : ''"
              @click="wireKindFilter = 'event'"
            >
              Event
            </button>
            <button
              type="button"
              class="md-segmented-item"
              :class="wireKindFilter === 'action' ? 'md-segmented-active' : ''"
              @click="wireKindFilter = 'action'"
            >
              Action
            </button>
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-1.5">
          <MdSelect
            v-model="simForm.messageType"
            :options="simMessageTypeOptions"
            size="sm"
            class="w-auto min-w-28"
          />
          <input
            v-model="simForm.text"
            type="text"
            placeholder="消息内容，如 #xbot"
            class="md-field md-field-sm w-40 font-mono"
          />
          <button
            type="button"
            class="md-btn-tonal md-btn-sm"
            :disabled="!selectedBotId || simulating"
            @click="triggerSimulateInbound"
          >
            <Sparkles class="w-3.5 h-3.5" />
            <span>注入</span>
          </button>
          <button
            v-if="wireFrames.length > 0"
            type="button"
            class="md-icon-btn md-icon-btn-sm hover:text-md-error"
            title="清空抓包"
            @click="wireFrames = []"
          >
            <Trash2 class="w-4 h-4" />
          </button>
        </div>
      </div>

      <div
        v-if="filteredWireFrames.length === 0"
        class="md-pane p-10 text-center md-caption"
      >
        正在监听信令流，可执行动作或点击右上角「注入」捕获实时报文
      </div>

      <div v-else class="md-list">
        <div
          v-for="frame in filteredWireFrames"
          :key="frame.seq"
        >
          <button
            type="button"
            class="md-list-row w-full text-left cursor-pointer hover:bg-md-on-surface/4"
            @click="expandedWireSeqs[frame.seq] = !expandedWireSeqs[frame.seq]"
          >
            <div class="flex items-center gap-2.5 min-w-0">
              <span class="font-mono text-xs text-md-on-surface-variant tabular-nums shrink-0">
                {{ frame.time }}
              </span>
              <span
                class="md-badge font-mono uppercase shrink-0"
                :class="frame.kind === 'event' ? 'md-badge-tonal' : 'md-badge-neutral'"
              >
                {{ frame.kind }}
              </span>
              <span class="font-mono text-xs text-md-primary shrink-0">#{{ frame.botId }}</span>
              <span class="md-body truncate">{{ frame.summary }}</span>
            </div>
            <div class="flex items-center gap-1.5 shrink-0">
              <span class="md-caption">JSON</span>
              <ChevronUp
                v-if="expandedWireSeqs[frame.seq]"
                class="w-4 h-4 text-md-on-surface-variant"
              />
              <ChevronDown v-else class="w-4 h-4 text-md-on-surface-variant" />
            </div>
          </button>
          <div v-if="expandedWireSeqs[frame.seq]" class="px-4 pb-4">
            <JsonTree :value="frame.payload" max-height="280px" />
          </div>
        </div>
      </div>
    </div>

    <!-- Tab 4: Integrated Live Logs -->
    <LogsView v-else />
  </div>
</template>
