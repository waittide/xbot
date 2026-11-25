<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { Play, Send, Sparkles, Search, Radio, Pause } from 'lucide-vue-next'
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
const messageBuilderSegs = ref<OneBotSegment[]>([
  { type: 'text', data: { text: 'Hello from SnowLagrange!' } },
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
  { type: 'text', data: { text: ' 这是一条通过可视化消息构建器发送的消息！' } },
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
  if (meta) {
    for (const p of meta.params) {
      if (p.role === 'group_id' && groupOptions.value[0]) {
        nextForm[p.name] = String(groupOptions.value[0].group_id)
      } else if (p.role === 'user_id' && friendOptions.value[0]) {
        nextForm[p.name] = String(friendOptions.value[0].user_id)
      } else {
        nextForm[p.name] = ''
      }
    }
  }
  formValues.value = nextForm
  rawJsonParams.value = JSON.stringify(nextForm, null, 2)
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
      pushToast('消息已成功发送！', 'success')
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
    pushToast('已注入模拟收信事件，可在抓包列表查看转换结果', 'success')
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
  <div class="space-y-4 max-w-7xl mx-auto">
    <!-- Top Bar: 4 Tabs + Account Selector -->
    <div class="card-elevated p-3.5 flex flex-wrap items-center justify-between gap-3">
      <div class="flex flex-wrap gap-1.5">
        <button
          v-for="t in [
            { id: 'tester', label: '动作测试台' },
            { id: 'composer', label: '可视化消息构建' },
            { id: 'wiretap', label: '实时活动抓包' },
            { id: 'catalog', label: 'API 浏览器' },
          ] as const"
          :key="t.id"
          type="button"
          class="px-3.5 py-1.5 rounded-xl text-xs font-semibold transition cursor-pointer"
          :class="
            activeTab === t.id
              ? 'bg-primary text-primary-fg shadow-xs'
              : 'bg-muted/70 text-muted-fg hover:text-foreground'
          "
          @click="activeTab = t.id"
        >
          {{ t.label }}
        </button>
      </div>

      <div class="flex items-center gap-2 text-xs">
        <span class="text-muted-fg">当前操作账号：</span>
        <select
          v-model="selectedUin"
          class="px-3 py-1.5 rounded-xl bg-muted/70 border border-border font-mono tabular-nums"
        >
          <option value="" disabled>选择账号</option>
          <option v-for="a in appStore.accounts" :key="a.uin" :value="a.uin">
            {{ a.nickname }} ({{ a.uin }})
          </option>
        </select>
      </div>
    </div>

    <!-- Tab 1: Action Tester -->
    <div v-show="activeTab === 'tester'" class="grid grid-cols-1 lg:grid-cols-12 gap-4">
      <div class="lg:col-span-7 card-elevated p-5 space-y-4">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div class="flex items-center gap-2">
            <select
              v-model="selectedActionName"
              class="px-3 py-2 rounded-xl text-xs font-mono font-semibold bg-muted border border-border"
            >
              <option v-for="a in actions" :key="a.name" :value="a.name">
                [{{ a.category }}] {{ a.name }} — {{ a.summary }}
              </option>
            </select>
            <span
              v-if="currentAction"
              class="px-2 py-0.5 rounded-full text-[11px] font-medium"
              :class="
                currentAction.readOnly
                  ? 'bg-emerald-500/15 text-emerald-600 dark:text-emerald-300'
                  : 'bg-amber-500/15 text-amber-600 dark:text-amber-300'
              "
            >
              {{ currentAction.readOnly ? '只读 · 安全' : '有副作用' }}
            </span>
          </div>

          <button
            type="button"
            class="text-xs text-primary hover:underline cursor-pointer"
            @click="jsonMode = !jsonMode"
          >
            {{ jsonMode ? '切换表单模式' : '切换原始 JSON' }}
          </button>
        </div>

        <div v-if="jsonMode" class="space-y-1.5">
          <span class="text-xs text-muted-fg">请求参数 JSON (`params`)</span>
          <textarea
            v-model="rawJsonParams"
            rows="10"
            class="w-full p-3 rounded-xl text-xs font-mono bg-muted/60 border border-border focus:outline-none focus:border-primary"
          />
        </div>

        <div v-else class="space-y-3">
          <div
            v-if="!currentAction || currentAction.params.length === 0"
            class="py-6 text-center text-xs text-muted-fg border border-dashed border-border rounded-xl"
          >
            该动作无需任何输入参数，可直接点击下方执行
          </div>

          <div v-for="p in currentAction?.params || []" :key="p.name" class="space-y-1.5">
            <label class="flex items-center justify-between text-xs">
              <span class="font-mono font-semibold">
                {{ p.name }}
                <span v-if="p.required" class="text-rose-500">*</span>
              </span>
              <span class="text-muted-fg">{{ p.desc }} ({{ p.type }})</span>
            </label>

            <MessageBuilder v-if="p.type === 'message'" v-model="messageBuilderSegs" />

            <select
              v-else-if="p.role === 'group_id' && groupOptions.length > 0"
              v-model="formValues[p.name]"
              class="w-full px-3 py-2 rounded-xl text-xs bg-muted/60 border border-border font-mono"
            >
              <option v-for="g in groupOptions" :key="g.group_id" :value="String(g.group_id)">
                {{ g.group_name }} ({{ g.group_id }})
              </option>
            </select>

            <select
              v-else-if="p.role === 'user_id' && friendOptions.length > 0"
              v-model="formValues[p.name]"
              class="w-full px-3 py-2 rounded-xl text-xs bg-muted/60 border border-border font-mono"
            >
              <option v-for="f in friendOptions" :key="f.user_id" :value="String(f.user_id)">
                {{ f.nickname }} ({{ f.user_id }})
              </option>
            </select>

            <input
              v-else
              v-model="formValues[p.name]"
              type="text"
              :placeholder="p.desc"
              class="w-full px-3 py-2 rounded-xl text-xs bg-muted/60 border border-border font-mono focus:outline-none focus:border-primary"
            />
          </div>
        </div>

        <button
          type="button"
          :disabled="invoking"
          class="w-full py-2.5 rounded-xl bg-primary text-primary-fg text-xs font-semibold shadow-xs hover:opacity-95 transition inline-flex items-center justify-center gap-1.5 cursor-pointer"
          @click="runActionTest"
        >
          <Play class="w-3.5 h-3.5" />
          <span>{{ invoking ? '调用中...' : `执行 ${selectedActionName}` }}</span>
        </button>
      </div>

      <div class="lg:col-span-5 card-elevated p-5 space-y-3">
        <div class="flex items-center justify-between">
          <h3 class="text-sm font-semibold">OneBot v11 响应结果</h3>
          <span v-if="lastMs !== null" class="text-xs font-mono text-emerald-500 tabular-nums">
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
    <div v-show="activeTab === 'composer'" class="grid grid-cols-1 lg:grid-cols-12 gap-4">
      <div class="lg:col-span-7 card-elevated p-5 space-y-4">
        <h3 class="text-sm font-semibold">可视化消息段编排器</h3>
        <div class="grid grid-cols-1 sm:grid-cols-3 gap-3 text-xs">
          <label class="space-y-1">
            <span class="text-muted-fg">会话类型</span>
            <select v-model="composerType" class="w-full px-3 py-2 rounded-xl bg-muted/60 border border-border">
              <option value="group">群聊消息 (group)</option>
              <option value="private">私聊消息 (private)</option>
            </select>
          </label>
          <label class="sm:col-span-2 space-y-1">
            <span class="text-muted-fg">{{ composerType === 'group' ? '目标群号' : '目标好友 QQ 号' }}</span>
            <input
              v-model="composerTarget"
              type="text"
              class="w-full px-3 py-2 rounded-xl bg-muted/60 border border-border font-mono tabular-nums"
            />
          </label>
        </div>

        <MessageBuilder v-model="composerSegs" />

        <button
          type="button"
          :disabled="composerSending"
          class="w-full py-2.5 rounded-xl bg-primary text-primary-fg text-xs font-semibold inline-flex items-center justify-center gap-1.5 cursor-pointer"
          @click="sendComposedMessage"
        >
          <Send class="w-3.5 h-3.5" />
          <span>{{ composerSending ? '发送中...' : '立即发送该消息' }}</span>
        </button>
      </div>

      <div class="lg:col-span-5 card-elevated p-5 space-y-3">
        <h3 class="text-sm font-semibold">OneBot v11 消息段 JSON 预览</h3>
        <JsonTree :value="composerSegs" max-height="460px" />
      </div>
    </div>

    <!-- Tab 3: Live Activity Wiretap -->
    <div v-show="activeTab === 'wiretap'" class="card-elevated p-5 space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex items-center gap-1.5">
          <button
            v-for="f in [
              { id: 'all', label: '全部活动' },
              { id: 'event', label: '事件上报' },
              { id: 'action', label: 'API 调用' },
            ] as const"
            :key="f.id"
            type="button"
            class="px-3 py-1 rounded-lg text-xs font-medium cursor-pointer"
            :class="wiretapFilter === f.id ? 'bg-primary text-primary-fg' : 'bg-muted text-muted-fg'"
            @click="wiretapFilter = f.id"
          >
            {{ f.label }}
          </button>
        </div>

        <div class="flex items-center gap-2">
          <button
            type="button"
            class="inline-flex items-center gap-1 px-3 py-1.5 rounded-xl text-xs font-medium bg-accent text-primary border border-primary/30 cursor-pointer"
            @click="triggerSimulatedIncoming"
          >
            <Sparkles class="w-3.5 h-3.5" />
            <span>模拟收到群消息</span>
          </button>
          <button
            type="button"
            class="inline-flex items-center gap-1 px-3 py-1.5 rounded-xl text-xs border border-border bg-muted/60 cursor-pointer"
            @click="wiretapPaused = !wiretapPaused"
          >
            <Radio v-if="wiretapPaused" class="w-3.5 h-3.5 text-emerald-500" />
            <Pause v-else class="w-3.5 h-3.5 text-amber-500" />
            <span>{{ wiretapPaused ? '继续捕获' : '暂停捕获' }}</span>
          </button>
        </div>
      </div>

      <div v-if="filteredWiretap.length === 0" class="py-12 text-center text-xs text-muted-fg">
        正在监听实时 OneBot 事件与动作流，可点击右上角「模拟收到群消息」立即观测上报包...
      </div>

      <div v-else class="space-y-2.5 max-h-[540px] overflow-y-auto pr-1">
        <details
          v-for="item in filteredWiretap"
          :key="item.id"
          class="rounded-xl border border-border bg-muted/35 p-3"
        >
          <summary class="cursor-pointer flex items-center justify-between text-xs font-mono">
            <span class="flex items-center gap-2">
              <span
                class="px-2 py-0.5 rounded text-[10px] font-bold uppercase"
                :class="
                  item.kind === 'event'
                    ? 'bg-emerald-500/15 text-emerald-600 dark:text-emerald-300'
                    : 'bg-primary/15 text-primary'
                "
              >
                {{ item.kind }}
              </span>
              <span class="text-muted-fg">({{ item.uin }})</span>
              <span class="font-semibold text-foreground">{{ item.summary }}</span>
            </span>
            <span v-if="item.ms !== undefined" class="text-muted-fg tabular-nums">
              {{ item.ms }} ms
            </span>
          </summary>
          <div class="mt-2.5">
            <JsonTree :value="item.payload" max-height="260px" />
          </div>
        </details>
      </div>
    </div>

    <!-- Tab 4: API Catalog Browser -->
    <div v-show="activeTab === 'catalog'" class="card-elevated p-5 space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex flex-wrap gap-1.5">
          <button
            v-for="cat in categories"
            :key="cat"
            type="button"
            class="px-3 py-1 rounded-lg text-xs font-medium cursor-pointer"
            :class="
              catalogCategory === cat
                ? 'bg-primary text-primary-fg'
                : 'bg-muted text-muted-fg hover:text-foreground'
            "
            @click="catalogCategory = cat"
          >
            {{ cat }}
          </button>
        </div>
        <div class="relative">
          <Search class="w-3.5 h-3.5 text-muted-fg absolute left-2.5 top-1/2 -translate-y-1/2" />
          <input
            v-model="catalogSearch"
            type="text"
            placeholder="搜索动作名称或说明..."
            class="pl-8 pr-3 py-1.5 rounded-xl text-xs bg-muted/70 border border-border w-56 focus:outline-none focus:border-primary"
          />
        </div>
      </div>

      <div class="grid grid-cols-1 md:grid-cols-2 gap-3">
        <div
          v-for="act in filteredCatalog"
          :key="act.name"
          class="p-4 rounded-xl border border-border bg-muted/30 flex flex-col justify-between gap-3"
        >
          <div class="space-y-1">
            <div class="flex items-center justify-between gap-2">
              <span class="font-mono text-sm font-bold text-primary">{{ act.name }}</span>
              <span class="text-[11px] px-2 py-0.5 rounded bg-card border border-border text-muted-fg">
                {{ act.category }}
              </span>
            </div>
            <p class="text-xs text-muted-fg">{{ act.summary }}</p>
            <div class="text-[11px] font-mono text-muted-fg pt-1">
              Returns: {{ act.returns }}
            </div>
          </div>

          <div class="flex items-center justify-between pt-2 border-t border-border/60 text-xs">
            <span class="text-muted-fg">参数: {{ act.params.length }} 个</span>
            <button
              type="button"
              class="px-2.5 py-1 rounded-lg bg-primary text-primary-fg font-medium hover:opacity-95 cursor-pointer"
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
