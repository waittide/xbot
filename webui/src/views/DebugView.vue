<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { Play, Send, Sparkles, Search, Radio, Pause, Check } from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import { connectSse, type SseSubscription } from '../api/sse'
import type { ActionMeta, OneBotSegment } from '../api/types'
import JsonTree from '../components/JsonTree.vue'
import MessageBuilder from '../components/MessageBuilder.vue'
import { appStore, pushToast, refreshAccountsAndConnections } from '../stores/app'

const route = useRoute()

const activeTab = ref<'tester' | 'composer' | 'wiretap' | 'catalog'>('tester')
const selectedUin = ref('')
const actions = ref<ActionMeta[]>([])
const selectedActionName = ref('get_login_info')
const jsonMode = ref(false)
const rawJsonParams = ref('{}')
const formValues = ref<Record<string, string>>({})
const boolValues = ref<Record<string, boolean>>({})
const messageBuilderSegs = ref<OneBotSegment[]>([
  { type: 'text', data: { text: 'Hello from SnowLagrange MD3!' } },
])
const invoking = ref(false)
const lastResponse = ref<unknown>(null)
const lastMs = ref<number | null>(null)

// Live picker options fetched from current bot
const groupOptions = ref<Array<{ group_id: number; group_name: string }>>([])
const friendOptions = ref<Array<{ user_id: number; nickname: string }>>([])

// Standalone Composer state
const composerType = ref<'group' | 'private'>('group')
const composerTarget = ref('888001')
const composerSegs = ref<OneBotSegment[]>([
  { type: 'at', data: { qq: '20001' } },
  { type: 'text', data: { text: ' 这是一条通过 MD3 可视化消息构建器发送的消息！' } },
])
const composerSending = ref(false)

// Live Activity Wiretap state
interface WiretapRow {
  id: number
  kind: 'event' | 'action'
  uin: string
  summary: string
  ms?: number
  payload: unknown
}
const wiretapRows = ref<WiretapRow[]>([])
const wiretapFilter = ref<'all' | 'event' | 'action'>('all')
const wiretapPaused = ref(false)
let wireSeq = 1
let debugSub: SseSubscription | null = null

// Catalog Browser state
const catalogSearch = ref('')
const catalogCategory = ref('全部')

const currentAction = computed(() =>
  actions.value.find((a) => a.name === selectedActionName.value),
)

const categories = computed(() => {
  const set = new Set<string>(['全部'])
  for (const a of actions.value) set.add(a.category)
  return Array.from(set)
})

const filteredCatalog = computed(() => {
  const q = catalogSearch.value.trim().toLowerCase()
  return actions.value.filter((a) => {
    if (catalogCategory.value !== '全部' && a.category !== catalogCategory.value) {
      return false
    }
    if (!q) return true
    return (
      a.name.toLowerCase().includes(q) ||
      a.summary.toLowerCase().includes(q) ||
      a.aliases.some((al) => al.toLowerCase().includes(q))
    )
  })
})

const filteredWiretap = computed(() =>
  wiretapRows.value.filter(
    (r) => wiretapFilter.value === 'all' || r.kind === wiretapFilter.value,
  ),
)

watch(selectedActionName, (name) => {
  const meta = actions.value.find((a) => a.name === name)
  const nextForm: Record<string, string> = {}
  const nextBool: Record<string, boolean> = {}
  if (meta) {
    for (const p of meta.params) {
      if (p.type === 'bool') {
        nextBool[p.name] = p.name === 'approve' || p.name === 'enable' || p.name === 'set'
      } else if (p.role === 'group_id' && groupOptions.value[0]) {
        nextForm[p.name] = String(groupOptions.value[0].group_id)
      } else if (p.role === 'user_id' && friendOptions.value[0]) {
        nextForm[p.name] = String(friendOptions.value[0].user_id)
      } else {
        nextForm[p.name] = ''
      }
    }
  }
  formValues.value = nextForm
  boolValues.value = nextBool
  rawJsonParams.value = JSON.stringify({ ...nextForm, ...nextBool }, null, 2)
})

watch(selectedUin, async (uin) => {
  if (!uin) return
  try {
    const [gRes, fRes] = await Promise.all([
      apiFetch<{ data: Array<{ group_id: number; group_name: string }> }>(
        '/api/debug/invoke',
        {
          method: 'POST',
          body: JSON.stringify({ uin, action: 'get_group_list', params: {} }),
        },
      ),
      apiFetch<{ data: Array<{ user_id: number; nickname: string }> }>(
        '/api/debug/invoke',
        {
          method: 'POST',
          body: JSON.stringify({ uin, action: 'get_friend_list', params: {} }),
        },
      ),
    ])
    groupOptions.value = Array.isArray(gRes.data) ? gRes.data : []
    friendOptions.value = Array.isArray(fRes.data) ? fRes.data : []
  } catch {
    // ignore
  }
})

async function runActionTest() {
  if (!selectedUin.value) {
    pushToast('请先选择一个在线机器人账号', 'error')
    return
  }
  invoking.value = true
  const t0 = performance.now()
  try {
    let paramsObj: Record<string, unknown> = {}
    if (jsonMode.value) {
      paramsObj = JSON.parse(rawJsonParams.value || '{}')
    } else {
      for (const p of currentAction.value?.params || []) {
        if (p.type === 'message') {
          paramsObj[p.name] = messageBuilderSegs.value
        } else if (p.type === 'bool') {
          paramsObj[p.name] = Boolean(boolValues.value[p.name])
        } else {
          const raw = formValues.value[p.name]
          if (raw !== undefined && raw !== '') {
            paramsObj[p.name] = raw
          }
        }
      }
    }

    const res = await apiFetch('/api/debug/invoke', {
      method: 'POST',
      body: JSON.stringify({
        uin: selectedUin.value,
        action: selectedActionName.value,
        params: paramsObj,
      }),
    })
    lastMs.value = Math.round(performance.now() - t0)
    lastResponse.value = res
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '调用失败', 'error')
  } finally {
    invoking.value = false
  }
}

async function sendComposedMessage() {
  if (!selectedUin.value) {
    pushToast('请先选择发送账号', 'error')
    return
  }
  composerSending.value = true
  try {
    const isForward =
      composerSegs.value.length > 0 &&
      composerSegs.value.every((s) => s.type === 'node')
    const action = isForward
      ? composerType.value === 'group'
        ? 'send_group_forward_msg'
        : 'send_private_forward_msg'
      : composerType.value === 'group'
        ? 'send_group_msg'
        : 'send_private_msg'

    const params =
      composerType.value === 'group'
        ? {
            group_id: composerTarget.value,
            [isForward ? 'messages' : 'message']: composerSegs.value,
          }
        : {
            user_id: composerTarget.value,
            [isForward ? 'messages' : 'message']: composerSegs.value,
          }

    const res = await apiFetch<{ retcode: number; data: unknown; message?: string }>(
      '/api/debug/invoke',
      {
        method: 'POST',
        body: JSON.stringify({ uin: selectedUin.value, action, params }),
      },
    )
    lastResponse.value = res
    if (res.retcode === 0) {
      pushToast('消息已成功发送', 'success')
    } else {
      pushToast(res.message || '发送返回错误', 'error')
    }
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '发送失败', 'error')
  } finally {
    composerSending.value = false
  }
}

async function triggerSimulatedIncoming() {
  if (!selectedUin.value) return
  try {
    await apiFetch('/api/debug/simulate-event', {
      method: 'POST',
      body: JSON.stringify({
        uin: selectedUin.value,
        messageType: 'group',
        groupId: 888001,
        senderId: 20001,
        senderName: 'Alice',
        text: '你好 Bot！这是一条联调模拟群消息',
      }),
    })
    pushToast('已注入模拟收信事件，可在抓包流中查看转换结果', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '模拟失败', 'error')
  }
}

function tryInTester(name: string) {
  selectedActionName.value = name
  activeTab.value = 'tester'
}

onMounted(async () => {
  if (appStore.accounts.length === 0) {
    await refreshAccountsAndConnections()
  }
  const qUin = String(route.query.uin || '')
  selectedUin.value =
    qUin && appStore.accounts.some((a) => a.uin === qUin)
      ? qUin
      : appStore.accounts[0]?.uin || ''

  try {
    const cat = await apiFetch<{ actions: ActionMeta[] }>('/api/debug/actions')
    actions.value = cat.actions || []
  } catch {
    // ignore
  }

  debugSub = connectSse('/api/debug/stream', (raw) => {
    if (wiretapPaused.value) return
    const frame = raw as {
      kind?: string
      uin?: string
      action?: string
      ms?: number
      event?: Record<string, unknown>
      response?: { retcode?: number }
    }
    if (frame.kind === 'event' && frame.event) {
      wiretapRows.value.unshift({
        id: wireSeq++,
        kind: 'event',
        uin: frame.uin || '',
        summary: `${frame.event.post_type}${frame.event.message_type ? '.' + frame.event.message_type : ''}${frame.event.notice_type ? '.' + frame.event.notice_type : ''}`,
        payload: frame.event,
      })
    } else if (frame.kind === 'action' && frame.action) {
      wiretapRows.value.unshift({
        id: wireSeq++,
        kind: 'action',
        uin: frame.uin || '',
        summary: `${frame.action} -> retcode=${frame.response?.retcode ?? 0}`,
        ms: frame.ms,
        payload: frame,
      })
    }
    if (wiretapRows.value.length > 300) {
      wiretapRows.value.length = 300
    }
  })
})

onUnmounted(() => {
  debugSub?.close()
})
</script>

<template>
  <div class="space-y-5 max-w-7xl mx-auto">
    <!-- Top MD3 Primary Tabs + Account Picker -->
    <div class="md-card-outlined overflow-hidden">
      <div class="flex flex-wrap items-center justify-between gap-3 px-4 pt-1.5">
        <div class="md-tabs-bar !border-b-0">
          <button
            v-for="t in [
              { id: 'tester', label: '动作测试台' },
              { id: 'composer', label: '可视化消息构建' },
              { id: 'wiretap', label: '实时活动抓包' },
              { id: 'catalog', label: 'API 浏览器' },
            ] as const"
            :key="t.id"
            type="button"
            class="md-tab-btn"
            :class="activeTab === t.id ? 'md-tab-btn-active' : ''"
            @click="activeTab = t.id"
          >
            {{ t.label }}
          </button>
        </div>

        <div class="flex items-center gap-2.5 my-2">
          <span class="md-label-medium text-md-on-surface-variant shrink-0">操作账号</span>
          <select
            v-model="selectedUin"
            class="md-select !w-52 !py-1.5 font-mono tabular-nums !text-xs"
          >
            <option value="" disabled>选择账号</option>
            <option v-for="a in appStore.accounts" :key="a.uin" :value="a.uin">
              {{ a.nickname }} ({{ a.uin }})
            </option>
          </select>
        </div>
      </div>
      <div class="border-t border-md-outline-variant" />
    </div>

    <!-- Tab 1: Action Tester -->
    <div v-show="activeTab === 'tester'" class="grid grid-cols-1 lg:grid-cols-12 gap-5">
      <div class="lg:col-span-7 md-card-elevated p-6 space-y-5">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="flex flex-wrap items-center gap-2.5 flex-1 min-w-60">
            <select
              v-model="selectedActionName"
              class="md-select font-mono !text-xs flex-1"
            >
              <option v-for="a in actions" :key="a.name" :value="a.name">
                [{{ a.category }}] {{ a.name }} — {{ a.summary }}
              </option>
            </select>
            <span
              v-if="currentAction"
              class="px-3 py-1 rounded-full md-label-small shrink-0"
              :class="
                currentAction.readOnly
                  ? 'bg-md-secondary-container text-md-on-secondary-container'
                  : 'bg-md-tertiary-container text-md-on-tertiary-container'
              "
            >
              {{ currentAction.readOnly ? '只读 · 安全' : '有状态变更' }}
            </span>
          </div>

          <div class="md-segmented">
            <button
              type="button"
              class="md-segmented-item !h-8 !px-3 !text-xs"
              :class="!jsonMode ? 'md-segmented-active' : ''"
              @click="jsonMode = false"
            >
              表单
            </button>
            <button
              type="button"
              class="md-segmented-item !h-8 !px-3 !text-xs"
              :class="jsonMode ? 'md-segmented-active' : ''"
              @click="jsonMode = true"
            >
              JSON
            </button>
          </div>
        </div>

        <div v-if="jsonMode" class="space-y-1.5">
          <span class="md-label-medium text-md-on-surface-variant">
            请求参数 JSON (`params`)
          </span>
          <textarea
            v-model="rawJsonParams"
            rows="10"
            class="md-textarea font-mono !text-xs"
          />
        </div>

        <div v-else class="space-y-4">
          <div
            v-if="!currentAction || currentAction.params.length === 0"
            class="py-8 text-center md-body-small text-md-on-surface-variant border border-dashed border-md-outline-variant rounded-2xl"
          >
            该动作无需输入参数，可直接点击下方按钮执行调用
          </div>

          <div
            v-for="p in currentAction?.params || []"
            :key="p.name"
            class="space-y-1.5"
          >
            <!-- Boolean Param rendered as MD3 Switch -->
            <div
              v-if="p.type === 'bool'"
              class="flex items-center justify-between gap-4 p-3 rounded-2xl bg-md-surface-container"
            >
              <div>
                <div class="md-label-large font-mono">{{ p.name }}</div>
                <div class="md-body-small text-md-on-surface-variant">{{ p.desc }}</div>
              </div>
              <input v-model="boolValues[p.name]" type="checkbox" class="md-switch" />
            </div>

            <template v-else>
              <label class="flex items-center justify-between md-label-medium">
                <span class="font-mono text-md-on-surface">
                  {{ p.name }}
                  <span v-if="p.required" class="text-md-error">*</span>
                </span>
                <span class="text-md-on-surface-variant">{{ p.desc }} ({{ p.type }})</span>
              </label>

              <MessageBuilder
                v-if="p.type === 'message'"
                v-model="messageBuilderSegs"
              />

              <select
                v-else-if="p.role === 'group_id' && groupOptions.length > 0"
                v-model="formValues[p.name]"
                class="md-select font-mono"
              >
                <option
                  v-for="g in groupOptions"
                  :key="g.group_id"
                  :value="String(g.group_id)"
                >
                  {{ g.group_name }} ({{ g.group_id }})
                </option>
              </select>

              <select
                v-else-if="p.role === 'user_id' && friendOptions.length > 0"
                v-model="formValues[p.name]"
                class="md-select font-mono"
              >
                <option
                  v-for="f in friendOptions"
                  :key="f.user_id"
                  :value="String(f.user_id)"
                >
                  {{ f.nickname }} ({{ f.user_id }})
                </option>
              </select>

              <input
                v-else
                v-model="formValues[p.name]"
                type="text"
                :placeholder="p.desc"
                class="md-input font-mono"
              />
            </template>
          </div>
        </div>

        <button
          type="button"
          :disabled="invoking"
          class="md-btn-filled w-full !h-11"
          @click="runActionTest"
        >
          <Play class="w-4 h-4" />
          <span>{{ invoking ? '调用中...' : `执行 ${selectedActionName}` }}</span>
        </button>
      </div>

      <div class="lg:col-span-5 md-card-outlined p-6 space-y-3">
        <div class="flex items-center justify-between">
          <h3 class="md-title-medium">OneBot v11 响应结果</h3>
          <span
            v-if="lastMs !== null"
            class="px-2.5 py-0.5 rounded-full md-label-small font-mono tabular-nums bg-md-primary-container text-md-on-primary-container"
          >
            {{ lastMs }} ms
          </span>
        </div>
        <JsonTree
          :value="lastResponse ?? { tip: '执行动作后在此查看标准 OneBot v11 JSON 返回包' }"
          max-height="480px"
        />
      </div>
    </div>

    <!-- Tab 2: Visual Message Composer -->
    <div v-show="activeTab === 'composer'" class="grid grid-cols-1 lg:grid-cols-12 gap-5">
      <div class="lg:col-span-7 md-card-elevated p-6 space-y-4">
        <div>
          <h3 class="md-title-medium">可视化消息段编排器</h3>
          <p class="md-body-small text-md-on-surface-variant mt-0.5">
            支持多媒体本地文件直接上传与合并转发节点编排
          </p>
        </div>

        <div class="grid grid-cols-1 sm:grid-cols-3 gap-3.5">
          <label class="space-y-1">
            <span class="md-label-medium text-md-on-surface-variant">会话类型</span>
            <select v-model="composerType" class="md-select">
              <option value="group">群聊消息 (group)</option>
              <option value="private">私聊消息 (private)</option>
            </select>
          </label>
          <label class="sm:col-span-2 space-y-1">
            <span class="md-label-medium text-md-on-surface-variant">
              {{ composerType === 'group' ? '目标群号' : '目标好友 QQ 号' }}
            </span>
            <input
              v-model="composerTarget"
              type="text"
              class="md-input font-mono tabular-nums"
            />
          </label>
        </div>

        <MessageBuilder v-model="composerSegs" />

        <button
          type="button"
          :disabled="composerSending"
          class="md-btn-filled w-full !h-11"
          @click="sendComposedMessage"
        >
          <Send class="w-4 h-4" />
          <span>{{ composerSending ? '发送中...' : '立即发送该消息' }}</span>
        </button>
      </div>

      <div class="lg:col-span-5 md-card-outlined p-6 space-y-3">
        <h3 class="md-title-medium">OneBot v11 消息段 JSON 预览</h3>
        <JsonTree :value="composerSegs" max-height="480px" />
      </div>
    </div>

    <!-- Tab 3: Live Activity Wiretap -->
    <div v-show="activeTab === 'wiretap'" class="md-card-outlined p-6 space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="md-segmented">
          <button
            v-for="f in [
              { id: 'all', label: '全部活动' },
              { id: 'event', label: '事件上报' },
              { id: 'action', label: 'API 调用' },
            ] as const"
            :key="f.id"
            type="button"
            class="md-segmented-item"
            :class="wiretapFilter === f.id ? 'md-segmented-active' : ''"
            @click="wiretapFilter = f.id"
          >
            <Check v-if="wiretapFilter === f.id" class="w-3.5 h-3.5" />
            <span>{{ f.label }}</span>
          </button>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            class="md-btn-tonal !h-9"
            @click="triggerSimulatedIncoming"
          >
            <Sparkles class="w-4 h-4" />
            <span>模拟收到群消息</span>
          </button>
          <button
            type="button"
            class="md-btn-outlined !h-9"
            @click="wiretapPaused = !wiretapPaused"
          >
            <Radio v-if="wiretapPaused" class="w-4 h-4" />
            <Pause v-else class="w-4 h-4" />
            <span>{{ wiretapPaused ? '继续捕获' : '暂停捕获' }}</span>
          </button>
        </div>
      </div>

      <div
        v-if="filteredWiretap.length === 0"
        class="py-14 text-center md-body-medium text-md-on-surface-variant rounded-2xl bg-md-surface-container-low"
      >
        正在监听实时 OneBot 事件与动作流，点击右上角「模拟收到群消息」可立即观测上报包
      </div>

      <div v-else class="space-y-2.5 max-h-[540px] overflow-y-auto pr-1">
        <details
          v-for="item in filteredWiretap"
          :key="item.id"
          class="rounded-2xl bg-md-surface-container-low p-3.5"
        >
          <summary class="cursor-pointer flex items-center justify-between text-xs font-mono">
            <span class="flex items-center gap-2.5">
              <span
                class="px-2.5 py-0.5 rounded-full md-label-small uppercase"
                :class="
                  item.kind === 'event'
                    ? 'bg-md-tertiary-container text-md-on-tertiary-container'
                    : 'bg-md-primary-container text-md-on-primary-container'
                "
              >
                {{ item.kind }}
              </span>
              <span class="text-md-on-surface-variant">({{ item.uin }})</span>
              <span class="font-medium text-md-on-surface">{{ item.summary }}</span>
            </span>
            <span v-if="item.ms !== undefined" class="text-md-on-surface-variant tabular-nums">
              {{ item.ms }} ms
            </span>
          </summary>
          <div class="mt-3">
            <JsonTree :value="item.payload" max-height="260px" />
          </div>
        </details>
      </div>
    </div>

    <!-- Tab 4: API Catalog Browser -->
    <div v-show="activeTab === 'catalog'" class="md-card-outlined p-6 space-y-5">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex flex-wrap gap-2">
          <button
            v-for="cat in categories"
            :key="cat"
            type="button"
            class="md-chip"
            :class="catalogCategory === cat ? 'md-chip-selected' : ''"
            @click="catalogCategory = cat"
          >
            <Check v-if="catalogCategory === cat" class="w-3.5 h-3.5" />
            <span>{{ cat }}</span>
          </button>
        </div>

        <div
          class="h-10 pl-3.5 pr-4 rounded-full bg-md-surface-container-highest flex items-center gap-2 w-64"
        >
          <Search class="w-4 h-4 text-md-on-surface-variant shrink-0" />
          <input
            v-model="catalogSearch"
            type="text"
            placeholder="检索动作名称或描述..."
            class="bg-transparent border-none focus:outline-none md-body-small w-full"
          />
        </div>
      </div>

      <div class="grid grid-cols-1 md:grid-cols-2 gap-4">
        <div
          v-for="act in filteredCatalog"
          :key="act.name"
          class="p-5 rounded-2xl bg-md-surface-container-low flex flex-col justify-between gap-4"
        >
          <div class="space-y-1.5">
            <div class="flex items-center justify-between gap-2">
              <span class="font-mono md-title-small text-md-primary">{{ act.name }}</span>
              <span
                class="px-2.5 py-0.5 rounded-full md-label-small bg-md-secondary-container text-md-on-secondary-container"
              >
                {{ act.category }}
              </span>
            </div>
            <p class="md-body-small text-md-on-surface-variant">{{ act.summary }}</p>
            <div class="text-[11px] font-mono text-md-on-surface-variant pt-1">
              Returns: {{ act.returns }}
            </div>
          </div>

          <div
            class="flex items-center justify-between pt-3 border-t border-md-outline-variant/60 md-body-small"
          >
            <span class="text-md-on-surface-variant">参数: {{ act.params.length }} 个</span>
            <button
              type="button"
              class="md-btn-tonal !h-8 !px-3.5 !text-xs"
              @click="tryInTester(act.name)"
            >
              在测试台试一下
            </button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
