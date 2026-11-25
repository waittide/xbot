<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { Download, Trash2, Search, ArrowDownToLine, Check, WrapText } from 'lucide-vue-next'
import { apiFetch, getStoredToken } from '../api/client'
import { connectSse, type SseSubscription } from '../api/sse'
import type { LogEntry } from '../api/types'
import { pushToast } from '../stores/app'

const logs = ref<LogEntry[]>([])
const searchQuery = ref('')
const activeLevels = ref<string[]>(['trace', 'debug', 'info', 'warn', 'error'])
const serverLevel = ref('info')
const autoScroll = ref(true)
const wrapLines = ref(false)
const listContainer = ref<HTMLElement | null>(null)
let logSub: SseSubscription | null = null

const allLevels = ['trace', 'debug', 'info', 'warn', 'error'] as const

const filteredLogs = computed(() => {
  const q = searchQuery.value.trim().toLowerCase()
  return logs.value.filter((item) => {
    if (!activeLevels.value.includes(item.level)) return false
    if (!q) return true
    return (
      item.message.toLowerCase().includes(q) ||
      item.scope.toLowerCase().includes(q) ||
      (item.uin && item.uin.includes(q))
    )
  })
})

function toggleLevel(lvl: string) {
  const idx = activeLevels.value.indexOf(lvl)
  if (idx !== -1) {
    activeLevels.value.splice(idx, 1)
  } else {
    activeLevels.value.push(lvl)
  }
}

async function scrollBottom() {
  if (!autoScroll.value || !listContainer.value) return
  await nextTick()
  listContainer.value.scrollTop = listContainer.value.scrollHeight
}

async function changeServerLevel() {
  try {
    await apiFetch('/api/logs/level', {
      method: 'POST',
      body: JSON.stringify({ level: serverLevel.value }),
    })
    pushToast(`服务端采集级别已切换为 ${serverLevel.value.toUpperCase()}`, 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '切换失败', 'error')
  }
}

async function exportLogFile() {
  try {
    const resp = await fetch('/api/logs/export/trace', {
      headers: { 'X-SnowLuma-Token': getStoredToken() },
    })
    const blob = await resp.blob()
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = `ntqq_protocol_rs_${Date.now()}.log`
    a.click()
    URL.revokeObjectURL(url)
  } catch {
    pushToast('导出日志失败', 'error')
  }
}

onMounted(async () => {
  try {
    const [hist, lvl] = await Promise.all([
      apiFetch<{ list: LogEntry[] }>('/api/logs?limit=500'),
      apiFetch<{ level: string }>('/api/logs/level'),
    ])
    logs.value = hist.list || []
    serverLevel.value = lvl.level || 'info'
    void scrollBottom()
  } catch {
    // ignore
  }

  logSub = connectSse('/api/logs/stream', (payload) => {
    const obj = payload as Partial<LogEntry> & { type?: string }
    if (obj.type === 'ready' || !obj.id) return
    logs.value.push(obj as LogEntry)
    if (logs.value.length > 2000) {
      logs.value.splice(0, logs.value.length - 2000)
    }
    void scrollBottom()
  })
})

onUnmounted(() => {
  logSub?.close()
})
</script>

<template>
  <div
    class="h-[calc(100dvh-11.5rem)] md:h-[calc(100dvh-7.25rem)] flex flex-col md-card-outlined overflow-hidden max-w-7xl mx-auto"
  >
    <!-- MD3 Search & Filter Chip Toolbar -->
    <div
      class="p-4 border-b border-md-outline-variant flex flex-wrap items-center justify-between gap-3 bg-md-surface-container-low"
    >
      <div class="flex flex-wrap items-center gap-2.5">
        <!-- MD3 Pill Search Bar -->
        <div
          class="h-10 pl-3.5 pr-4 rounded-full bg-md-surface-container-highest flex items-center gap-2 w-60"
        >
          <Search class="w-4 h-4 text-md-on-surface-variant shrink-0" />
          <input
            v-model="searchQuery"
            type="text"
            placeholder="搜索日志 / 模块 / UIN..."
            class="bg-transparent border-none focus:outline-none md-body-small w-full text-md-on-surface"
          />
        </div>

        <!-- MD3 Multi-select Filter Chips -->
        <div class="flex flex-wrap items-center gap-1.5">
          <button
            v-for="lvl in allLevels"
            :key="lvl"
            type="button"
            class="md-chip font-mono uppercase !px-3"
            :class="activeLevels.includes(lvl) ? 'md-chip-selected' : ''"
            @click="toggleLevel(lvl)"
          >
            <Check v-if="activeLevels.includes(lvl)" class="w-3.5 h-3.5" />
            <span>{{ lvl }}</span>
          </button>
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <label class="inline-flex items-center gap-2 md-label-medium text-md-on-surface-variant">
          <span>采集等级</span>
          <select
            v-model="serverLevel"
            class="md-select !w-26 !py-1.5 font-mono uppercase !text-xs"
            @change="changeServerLevel"
          >
            <option v-for="l in allLevels" :key="l" :value="l">{{ l }}</option>
          </select>
        </label>

        <button
          type="button"
          class="md-chip"
          :class="autoScroll ? 'md-chip-selected' : ''"
          @click="autoScroll = !autoScroll"
        >
          <ArrowDownToLine class="w-3.5 h-3.5" />
          <span>跟随底部</span>
        </button>

        <button
          type="button"
          class="md-chip"
          :class="wrapLines ? 'md-chip-selected' : ''"
          @click="wrapLines = !wrapLines"
        >
          <WrapText class="w-3.5 h-3.5" />
          <span>自动换行</span>
        </button>

        <button
          type="button"
          class="md-icon-btn"
          title="导出日志文件 (.log)"
          @click="exportLogFile"
        >
          <Download class="w-4.5 h-4.5" />
        </button>

        <button
          type="button"
          class="md-icon-btn hover:!text-md-error"
          title="清空当前视图"
          @click="logs = []"
        >
          <Trash2 class="w-4.5 h-4.5" />
        </button>
      </div>
    </div>

    <!-- Monospace Log Viewport -->
    <div
      ref="listContainer"
      class="flex-1 overflow-auto p-3.5 font-mono text-xs space-y-1 bg-md-surface-container-lowest tabular-nums"
    >
      <div
        v-if="filteredLogs.length === 0"
        class="h-full flex items-center justify-center text-md-on-surface-variant md-body-medium font-sans"
      >
        暂无匹配的实时日志记录
      </div>

      <div
        v-for="row in filteredLogs"
        :key="row.id"
        class="px-2.5 py-1 rounded-lg hover:bg-md-surface-container flex items-start gap-2.5 leading-relaxed"
        :class="wrapLines ? 'whitespace-pre-wrap break-all' : 'whitespace-nowrap'"
      >
        <span class="text-md-on-surface-variant shrink-0">{{ row.time }}</span>
        <span
          class="px-2 py-0.2 rounded-full text-[10px] font-bold uppercase shrink-0"
          :class="{
            'bg-md-error-container text-md-on-error-container': row.level === 'error',
            'bg-md-tertiary-container text-md-on-tertiary-container': row.level === 'warn',
            'bg-md-primary-container text-md-on-primary-container': row.level === 'info',
            'bg-md-secondary-container text-md-on-secondary-container': row.level === 'debug',
            'bg-md-surface-container-high text-md-on-surface-variant': row.level === 'trace',
          }"
        >
          {{ row.level }}
        </span>
        <span class="text-md-primary shrink-0">[{{ row.scope }}]</span>
        <span class="text-md-on-surface">{{ row.message }}</span>
      </div>
    </div>
  </div>
</template>
