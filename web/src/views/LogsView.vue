<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { Download, Pause, Play, Search, Trash2 } from 'lucide-vue-next'
import { apiFetch, getStoredToken, handleUnauthorized } from '../api/client'
import { connectSse, type SseSubscription } from '../api/sse'
import type { LogEntry } from '../api/types'
import MdSelect, { type SelectOption } from '../components/MdSelect.vue'
import { appStore, pushToast } from '../stores/app'
import { formatBotOptionLabel } from '../utils/format'

const logs = ref<LogEntry[]>([])
const runtimeLevel = ref('info')
const filterLevel = ref('all')
const filterBotId = ref('all')
const keyword = ref('')
const paused = ref(false)
const scrollContainer = ref<HTMLElement | null>(null)

let logSub: SseSubscription | null = null

const levels = ['trace', 'debug', 'info', 'warn', 'error']

const runtimeLevelOptions: SelectOption[] = levels.map((lv) => ({
  value: lv,
  label: lv.toUpperCase(),
}))

const filterLevelOptions: SelectOption[] = [
  { value: 'all', label: '全部级别' },
  ...runtimeLevelOptions,
]

const filterBotOptions = computed<SelectOption[]>(() => [
  { value: 'all', label: '全部实例' },
  ...appStore.accounts.map((acc) => ({
    value: acc.botId,
    label: formatBotOptionLabel(acc),
  })),
])

const filteredLogs = computed(() => {
  const kw = keyword.value.trim().toLowerCase()
  return logs.value.filter((item) => {
    if (filterLevel.value !== 'all' && item.level.toLowerCase() !== filterLevel.value) {
      return false
    }
    if (filterBotId.value !== 'all' && (item.bot_id || '') !== filterBotId.value) {
      return false
    }
    if (
      kw &&
      !item.message.toLowerCase().includes(kw) &&
      !item.scope.toLowerCase().includes(kw)
    ) {
      return false
    }
    return true
  })
})

function levelBadgeClass(lv: string): string {
  switch (lv.toLowerCase()) {
    case 'error':
      return 'md-badge-error'
    case 'warn':
      return 'md-badge-warn'
    case 'info':
      return 'md-badge-tonal'
    default:
      return 'md-badge-neutral'
  }
}

async function scrollToBottom() {
  if (paused.value) return
  await nextTick()
  const el = scrollContainer.value
  if (el) {
    el.scrollTop = el.scrollHeight
  }
}

async function updateRuntimeLevel(nextLv: string) {
  try {
    const res = await apiFetch<{ level: string }>('/api/logs/level', {
      method: 'POST',
      body: JSON.stringify({ level: nextLv }),
    })
    runtimeLevel.value = res.level
    pushToast(`采集级别已切换为 ${res.level.toUpperCase()}`, 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '切换日志级别失败', 'error')
  }
}

async function exportLogs() {
  try {
    const resp = await fetch('/api/logs/export/trace', {
      headers: { 'X-XBot-Token': getStoredToken() },
    })
    if (resp.status === 401) {
      handleUnauthorized()
      return
    }
    const text = await resp.text()
    if (!resp.ok) {
      let errMsg = `导出失败 (HTTP ${resp.status})`
      try {
        const data = text ? (JSON.parse(text) as { message?: string }) : {}
        if (data.message) errMsg = data.message
      } catch {
        // ignore non-json error body
      }
      pushToast(errMsg, 'error')
      return
    }
    const blob = new Blob([text], { type: 'text/plain;charset=utf-8' })
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = `xbot_${Date.now()}.log`
    a.click()
    URL.revokeObjectURL(url)
    pushToast('已导出追踪日志', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '导出日志失败', 'error')
  }
}

async function clearServerLogs() {
  try {
    await apiFetch('/api/system/storage/cleanup', {
      method: 'POST',
      body: JSON.stringify({ scope: 'logs' }),
    })
    logs.value = []
    pushToast('已清空日志缓冲', 'info')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '清空日志失败', 'error')
  }
}

onMounted(async () => {
  try {
    const [recentRes, lvRes] = await Promise.all([
      apiFetch<{ list: LogEntry[] }>('/api/logs?limit=500'),
      apiFetch<{ level: string }>('/api/logs/level'),
    ])
    logs.value = recentRes.list || []
    runtimeLevel.value = lvRes.level || 'info'
    await scrollToBottom()
  } catch {
    // ignore
  }

  logSub = connectSse('/api/logs/stream', (msg) => {
    const entry = msg as Partial<LogEntry> & { type?: string }
    if (entry.type === 'ready' || typeof entry.id !== 'number') return
    logs.value.push(entry as LogEntry)
    if (logs.value.length > 1500) {
      logs.value.splice(0, logs.value.length - 1500)
    }
    void scrollToBottom()
  })
})

onUnmounted(() => {
  logSub?.close()
})
</script>

<template>
  <div class="h-[calc(100dvh-10.5rem)] min-h-96 flex flex-col gap-3">
    <!-- Compact Toolbar -->
    <div class="flex flex-wrap items-center justify-between gap-2 shrink-0">
      <div class="flex flex-wrap items-center gap-2 flex-1 min-w-56">
        <div class="relative flex-1 min-w-44 max-w-xs">
          <Search
            class="w-4 h-4 text-md-on-surface-variant absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none"
          />
          <input
            v-model="keyword"
            type="text"
            placeholder="检索模块或日志内容..."
            class="md-search"
          />
        </div>

        <MdSelect
          v-model="filterLevel"
          :options="filterLevelOptions"
          size="sm"
          class="w-auto min-w-28"
        />

        <MdSelect
          v-model="filterBotId"
          :options="filterBotOptions"
          size="sm"
          mono
          class="w-auto min-w-52"
        />
      </div>

      <div class="flex flex-wrap items-center gap-1.5">
        <span class="md-caption">采集</span>
        <MdSelect
          :model-value="runtimeLevel"
          :options="runtimeLevelOptions"
          size="sm"
          mono
          class="w-auto min-w-24"
          @update:model-value="updateRuntimeLevel"
        />

        <button
          type="button"
          class="md-btn-tonal md-btn-sm"
          @click="paused = !paused"
        >
          <Play v-if="paused" class="w-3.5 h-3.5" />
          <Pause v-else class="w-3.5 h-3.5" />
          <span>{{ paused ? '继续' : '暂停' }}</span>
        </button>

        <button
          type="button"
          class="md-btn-outlined md-btn-sm"
          @click="exportLogs"
        >
          <Download class="w-3.5 h-3.5" />
          <span>导出</span>
        </button>

        <button
          type="button"
          class="md-icon-btn md-icon-btn-sm hover:text-md-error"
          title="清空日志缓冲"
          @click="clearServerLogs"
        >
          <Trash2 class="w-4 h-4" />
        </button>
      </div>
    </div>

    <!-- Log Stream Viewport -->
    <div
      ref="scrollContainer"
      class="flex-1 md-pane p-3 overflow-y-auto font-mono text-xs space-y-0.5"
    >
      <div
        v-if="filteredLogs.length === 0"
        class="h-full flex items-center justify-center font-sans md-caption"
      >
        暂无匹配的日志条目
      </div>

      <div
        v-for="item in filteredLogs"
        :key="item.id"
        class="flex items-start gap-2 px-2 py-1 rounded-lg hover:bg-md-on-surface/4 leading-relaxed"
      >
        <span class="text-md-on-surface-variant shrink-0 tabular-nums">
          {{ item.time.slice(11, 19) || item.time }}
        </span>
        <span
          class="inline-flex items-center h-4.5 px-1.5 rounded-full text-[10px] font-medium uppercase shrink-0"
          :class="levelBadgeClass(item.level)"
        >
          {{ item.level }}
        </span>
        <span
          v-if="item.bot_id"
          class="text-md-on-surface-variant shrink-0 tabular-nums"
        >
          #{{ item.bot_id }}
        </span>
        <span class="text-md-primary shrink-0">[{{ item.scope }}]</span>
        <span class="text-md-on-surface break-all">{{ item.message }}</span>
      </div>
    </div>
  </div>
</template>
