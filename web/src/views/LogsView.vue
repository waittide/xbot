<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { Download, Pause, Play, Search, Trash2 } from 'lucide-vue-next'
import { apiFetch, getStoredToken, handleUnauthorized } from '../api/client'
import { connectSse, type SseSubscription } from '../api/sse'
import type { LogEntry } from '../api/types'
import { appStore, pushToast } from '../stores/app'

const logs = ref<LogEntry[]>([])
const runtimeLevel = ref('info')
const filterLevel = ref('all')
const filterBotId = ref('all')
const keyword = ref('')
const paused = ref(false)
const scrollContainer = ref<HTMLElement | null>(null)

let logSub: SseSubscription | null = null

const levels = ['trace', 'debug', 'info', 'warn', 'error']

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
      return 'bg-md-error-container text-md-on-error-container'
    case 'warn':
      return 'bg-amber-500/20 text-amber-800 dark:text-amber-200'
    case 'info':
      return 'bg-md-primary-container text-md-on-primary-container'
    default:
      return 'bg-md-surface-container-highest text-md-on-surface-variant'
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
    pushToast(`服务端日志采集级别已切换为 ${res.level.toUpperCase()}`, 'success')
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
      let errMsg = `导出日志文件失败 (HTTP ${resp.status})`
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
    pushToast('已导出追踪日志文件', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '导出日志文件失败', 'error')
  }
}

async function clearServerLogs() {
  try {
    await apiFetch('/api/system/storage/cleanup', {
      method: 'POST',
      body: JSON.stringify({ scope: 'logs' }),
    })
    logs.value = []
    pushToast('已清空内存环形日志缓冲', 'info')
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
  <div class="h-[calc(100dvh-7.5rem)] flex flex-col gap-4">
    <!-- Filter & Control Toolbar -->
    <div class="md-card-elevated p-4 flex flex-wrap items-center justify-between gap-3 shrink-0">
      <div class="flex flex-wrap items-center gap-2.5 flex-1 min-w-60">
        <div class="relative flex-1 min-w-48 max-w-xs">
          <Search
            class="w-4 h-4 text-md-on-surface-variant absolute left-3 top-1/2 -translate-y-1/2"
          />
          <input
            v-model="keyword"
            type="text"
            placeholder="检索模块或日志内容..."
            class="md-input !pl-9 !py-1.5"
          />
        </div>

        <select v-model="filterLevel" class="md-select !w-auto !py-1.5">
          <option value="all">显示级别：全部</option>
          <option v-for="lv in levels" :key="lv" :value="lv">
            仅看 {{ lv.toUpperCase() }}
          </option>
        </select>

        <select v-model="filterBotId" class="md-select !w-auto !py-1.5 font-mono">
          <option value="all">全部实例</option>
          <option
            v-for="acc in appStore.accounts"
            :key="acc.botId"
            :value="acc.botId"
          >
            #{{ acc.botId }} ({{ acc.nickname }})
          </option>
        </select>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <div class="flex items-center gap-1.5">
          <span class="md-label-small text-md-on-surface-variant">采集级别</span>
          <select
            :value="runtimeLevel"
            class="md-select !w-auto !py-1.5 font-mono"
            @change="updateRuntimeLevel(($event.target as HTMLSelectElement).value)"
          >
            <option v-for="lv in levels" :key="lv" :value="lv">
              {{ lv.toUpperCase() }}
            </option>
          </select>
        </div>

        <button
          type="button"
          class="md-btn-tonal !h-9 !px-3.5"
          @click="paused = !paused"
        >
          <Play v-if="paused" class="w-4 h-4" />
          <Pause v-else class="w-4 h-4" />
          <span>{{ paused ? '继续滚动' : '暂停滚动' }}</span>
        </button>

        <button
          type="button"
          class="md-btn-outlined !h-9 !px-3.5"
          @click="exportLogs"
        >
          <Download class="w-4 h-4" />
          <span>导出</span>
        </button>

        <button
          type="button"
          class="md-icon-btn hover:!text-md-error"
          title="清空日志缓冲"
          @click="clearServerLogs"
        >
          <Trash2 class="w-4 h-4" />
        </button>
      </div>
    </div>

    <!-- Live Log Stream Viewport -->
    <div
      ref="scrollContainer"
      class="flex-1 md-card-outlined p-3 overflow-y-auto font-mono text-xs space-y-1"
    >
      <div
        v-if="filteredLogs.length === 0"
        class="h-full flex items-center justify-center text-md-on-surface-variant font-sans md-body-medium"
      >
        暂无匹配的日志条目
      </div>

      <div
        v-for="item in filteredLogs"
        :key="item.id"
        class="flex items-start gap-2.5 px-2.5 py-1.5 rounded-lg hover:bg-md-surface-container-low leading-relaxed"
      >
        <span class="text-md-on-surface-variant shrink-0 tabular-nums">
          {{ item.time.slice(11, 19) || item.time }}
        </span>
        <span
          class="px-2 py-0.2 rounded-md text-[10px] font-semibold uppercase shrink-0"
          :class="levelBadgeClass(item.level)"
        >
          {{ item.level }}
        </span>
        <span
          v-if="item.bot_id"
          class="px-1.5 rounded bg-md-secondary-container text-md-on-secondary-container text-[11px] shrink-0 tabular-nums"
        >
          #{{ item.bot_id }}
        </span>
        <span class="text-md-primary shrink-0">[{{ item.scope }}]</span>
        <span class="text-md-on-surface break-all">{{ item.message }}</span>
      </div>
    </div>
  </div>
</template>
