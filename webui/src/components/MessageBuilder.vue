<script setup lang="ts">
import { Plus, Trash2, ArrowUp, ArrowDown } from 'lucide-vue-next'
import type { OneBotSegment } from '../api/types'

const props = defineProps<{
  modelValue: OneBotSegment[]
}>()

const emit = defineEmits<{
  'update:modelValue': [value: OneBotSegment[]]
}>()

const segmentTypes = [
  { type: 'text', label: '文本 (text)' },
  { type: 'at', label: '提及 (@at)' },
  { type: 'face', label: '表情 (face)' },
  { type: 'reply', label: '回复 (reply)' },
  { type: 'image', label: '图片 (image)' },
  { type: 'record', label: '语音 (record)' },
  { type: 'video', label: '视频 (video)' },
  { type: 'json', label: 'JSON 卡片 (json)' },
  { type: 'poke', label: '戳一戳 (poke)' },
  { type: 'dice', label: '骰子 (dice)' },
  { type: 'rps', label: '猜拳 (rps)' },
  { type: 'node', label: '转发节点 (node)' },
]

function defaultDataFor(type: string): Record<string, unknown> {
  switch (type) {
    case 'text':
      return { text: '你好，世界！' }
    case 'at':
      return { qq: '20001' }
    case 'face':
      return { id: '14' }
    case 'reply':
      return { id: '1' }
    case 'image':
      return { file: 'https://q1.qlogo.cn/g?b=qq&nk=10001&s=100' }
    case 'record':
      return { file: 'https://example.com/voice.amr' }
    case 'video':
      return { file: 'https://example.com/demo.mp4' }
    case 'json':
      return { data: '{"app":"com.tencent.miniapp","prompt":"测试卡片"}' }
    case 'poke':
      return { type: '1', id: '-1' }
    case 'node':
      return { user_id: '20001', nickname: 'Alice', content: '合并转发消息内容' }
    default:
      return {}
  }
}

function addSegment(type: string) {
  const next = [...props.modelValue, { type, data: defaultDataFor(type) }]
  emit('update:modelValue', next)
}

function removeSegment(idx: number) {
  const next = props.modelValue.filter((_, i) => i !== idx)
  emit('update:modelValue', next)
}

function moveSegment(idx: number, delta: number) {
  const target = idx + delta
  if (target < 0 || target >= props.modelValue.length) return
  const next = [...props.modelValue]
  const [item] = next.splice(idx, 1)
  if (item) {
    next.splice(target, 0, item)
    emit('update:modelValue', next)
  }
}

function updateField(idx: number, key: string, val: string) {
  const next = props.modelValue.map((seg, i) =>
    i === idx ? { ...seg, data: { ...seg.data, [key]: val } } : seg,
  )
  emit('update:modelValue', next)
}
</script>

<template>
  <div class="space-y-3">
    <div class="flex flex-wrap gap-1.5">
      <button
        v-for="st in segmentTypes"
        :key="st.type"
        type="button"
        class="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs font-medium bg-muted hover:bg-accent border border-border transition active:scale-[0.98] cursor-pointer"
        @click="addSegment(st.type)"
      >
        <Plus class="w-3 h-3 text-primary" />
        <span>{{ st.label }}</span>
      </button>
    </div>

    <div v-if="modelValue.length === 0" class="text-xs text-muted-fg py-4 text-center border border-dashed border-border rounded-xl">
      点击上方按钮添加 OneBot v11 消息段
    </div>

    <div class="space-y-2">
      <div
        v-for="(seg, idx) in modelValue"
        :key="idx"
        class="p-3 rounded-xl border border-border bg-card space-y-2"
      >
        <div class="flex items-center justify-between">
          <span class="text-xs font-semibold px-2 py-0.5 rounded-md bg-primary/15 text-primary font-mono">
            #{{ idx + 1 }} · {{ seg.type }}
          </span>
          <div class="flex items-center gap-1">
            <button
              type="button"
              class="p-1 rounded hover:bg-accent text-muted-fg cursor-pointer"
              :disabled="idx === 0"
              @click="moveSegment(idx, -1)"
            >
              <ArrowUp class="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              class="p-1 rounded hover:bg-accent text-muted-fg cursor-pointer"
              :disabled="idx === modelValue.length - 1"
              @click="moveSegment(idx, 1)"
            >
              <ArrowDown class="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              class="p-1 rounded hover:bg-rose-500/15 text-rose-500 cursor-pointer"
              @click="removeSegment(idx)"
            >
              <Trash2 class="w-3.5 h-3.5" />
            </button>
          </div>
        </div>

        <div v-if="Object.keys(seg.data).length > 0" class="grid grid-cols-1 sm:grid-cols-2 gap-2">
          <label
            v-for="(val, key) in seg.data"
            :key="String(key)"
            class="block space-y-1"
            :class="String(key) === 'text' || String(key) === 'data' || String(key) === 'content' ? 'sm:col-span-2' : ''"
          >
            <span class="text-[11px] font-mono text-muted-fg">{{ key }}</span>
            <input
              :value="String(val ?? '')"
              type="text"
              class="w-full px-2.5 py-1.5 rounded-lg text-xs bg-muted/60 border border-border focus:outline-none focus:border-primary"
              @input="updateField(idx, String(key), ($event.target as HTMLInputElement).value)"
            />
          </label>
        </div>
      </div>
    </div>
  </div>
</template>
