<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { Download, Trash2, Search, ArrowDownToLine } from 'lucide-vue-next'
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
    pushToast(`服务端日志级别已切换为 ${serverLevel.value.toUpperCase()}`, 'success')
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
  <div class="h-[calc(100dvh-6.75rem)] flex flex-col card-elevated overflow-hidden max-w-7xl mx-auto">
    <!-- Toolbar -->
    <div class="p-3.5 border-b border-border flex flex-wrap items-center justify-between gap-2.5 bg-card">
      <div class="flex flex-wrap items-center gap-2">
        <div class="relative">
          <Search class="w-3.5 h-3.5 text-muted-fg absolute left-2.5 top-1/2 -translate-y-1/2" />
          <input
            v-model="searchQuery"
            type="text"
            placeholder="过滤关键字 / 模块 / UIN..."
            class="pl-8 pr-3 py-1.5 rounded-xl text-xs bg-muted/70 border border-border focus:outline-none focus:border-primary w-52"
          />
        </div>

        <div class="flex items-center gap-1 bg-muted/60 p-1 rounded-xl border border-border/60">
          <button
            v-for="lvl in allLevels"
            :key="lvl"
            type="button"
            class="px-2 py-0.5 rounded-lg text-[11px] font-mono uppercase transition cursor-pointer"
            :class="
              activeLevels.includes(lvl)
                ? 'bg-primary text-primary-fg font-semibold'
                : 'text-muted-fg hover:text-foreground'
            "
            @click="toggleLevel(lvl)"
          >
            {{ lvl }}
          </button>
        </div>
      </div>

      <div class="flex items-center gap-2 text-xs">
        <label class="inline-flex items-center gap-1.5 text-muted-fg">
          <span>采集级别</span>
          <select
            v-model="serverLevel"
            class="px-2 py-1 rounded-lg bg-muted/70 border border-border font-mono uppercase text-foreground"
            @change="changeServerLevel"
          >
            <option v-for="l in allLevels" :key="l" :value="l">{{ l }}</option>
          </select>
        </label>

        <button
          type="button"
          class="px-2.5 py-1.5 rounded-lg border border-border transition cursor-pointer inline-flex items-center gap-1"
          :class="autoScroll ? 'bg-accent text-primary border-primary/40' : 'bg-muted/50 text-muted-fg'"
          @click="autoScroll = !autoScroll"
        >
          <ArrowDownToLine class="w-3.5 h-3.5" />
          <span>跟随底部</span>
        </button>

        <button
          type="button"
          class="px-2.5 py-1.5 rounded-lg border border-border transition cursor-pointer"
          :class="wrapLines ? 'bg-accent text-primary border-primary/40' : 'bg-muted/50 text-muted-fg'"
          @click="wrapLines = !wrapLines"
        >
          自动换行
        </button>

        <button
          type="button"
          class="p-1.5 rounded-lg hover:bg-accent text-muted-fg hover:text-foreground cursor-pointer"
          title="下载 .log 文件"
          @click="exportLogFile"
        >
          <Download class="w-4 h-4" />
        </button>

        <button
          type="button"
          class="p-1.5 rounded-lg hover:bg-rose-500/15 text-muted-fg hover:text-rose-500 cursor-pointer"
          title="清空当前视图"
          @click="logs = []"
        >
          <Trash2 class="w-4 h-4" />
        </button>
      </div>
    </div>

    <!-- Log Stream Viewport -->
    <div
      ref="listContainer"
      class="flex-1 overflow-auto p-3 font-mono text-xs space-y-1 bg-muted/25 tabular-nums"
    >
      <div
        v-if="filteredLogs.length === 0"
        class="h-full flex items-center justify-center text-muted-fg text-xs font-sans"
      >
        暂无匹配的实时日志记录
      </div>

      <div
        v-for="row in filteredLogs"
        :key="row.id"
        class="px-2 py-1 rounded hover:bg-accent/50 flex items-start gap-2 leading-relaxed"
        :class="wrapLines ? 'whitespace-pre-wrap break-all' : 'whitespace-nowrap'"
      >
        <span class="text-muted-fg shrink-0">{{ row.time }}</span>
        <span
          class="px-1.5 rounded text-[10px] font-bold uppercase shrink-0"
          :class="{
            'bg-rose-500/15 text-rose-600 dark:text-rose-400': row.level === 'error',
            'bg-amber-500/15 text-amber-600 dark:text-amber-400': row.level === 'warn',
            'bg-emerald-500/15 text-emerald-600 dark:text-emerald-400': row.level === 'info',
            'bg-sky-500/15 text-sky-600 dark:text-sky-400': row.level === 'debug',
            'bg-muted text-muted-fg': row.level === 'trace',
          }"
        >
          {{ row.level }}
        </span>
        <span class="text-primary/85 shrink-0">[{{ row.scope }}]</span>
        <span class="text-foreground">{{ row.message }}</span>
      </div>
    </div>
  </div>
</template>
