<script setup lang="ts">
import { ref } from 'vue'
import { ArrowDown, ArrowUp, Plus, Trash2, Upload } from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { OneBotSegment } from '../api/types'
import { pushToast } from '../stores/app'

const props = defineProps<{
  modelValue: OneBotSegment[]
}>()

const emit = defineEmits<{
  'update:modelValue': [value: OneBotSegment[]]
}>()

const uploadingIdx = ref<number | null>(null)

const segmentTypes = [
  { type: 'text', label: '文本' },
  { type: 'at', label: '@提及' },
  { type: 'face', label: '表情' },
  { type: 'reply', label: '回复' },
  { type: 'image', label: '图片' },
  { type: 'record', label: '语音' },
  { type: 'video', label: '视频' },
  { type: 'json', label: 'JSON' },
  { type: 'poke', label: '戳一戳' },
  { type: 'dice', label: '骰子' },
  { type: 'rps', label: '猜拳' },
  { type: 'node', label: '转发节点' },
]

function defaultDataFor(type: string): Record<string, unknown> {
  switch (type) {
    case 'text':
      return { text: '你好，XBot！' }
    case 'at':
      return { qq: '20001' }
    case 'face':
      return { id: '14' }
    case 'reply':
      return { id: '1' }
    case 'image':
      return { file: 'https://example.com/sample.png' }
    case 'record':
      return { file: 'https://example.com/voice.amr' }
    case 'video':
      return { file: 'https://example.com/demo.mp4' }
    case 'json':
      return { data: '{"app":"xbot.card","prompt":"测试卡片"}' }
    case 'poke':
      return { type: '1', id: '-1' }
    case 'node':
      return { user_id: '20001', nickname: 'Alice', content: '合并转发消息内容' }
    default:
      return {}
  }
}

function isMediaFileField(segType: string, key: string): boolean {
  return (
    key === 'file' &&
    (segType === 'image' || segType === 'record' || segType === 'video')
  )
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

async function handleUploadMedia(idx: number, ev: Event) {
  const input = ev.target as HTMLInputElement
  const file = input.files?.[0]
  input.value = ''
  if (!file) return

  uploadingIdx.value = idx
  try {
    const buf = await file.arrayBuffer()
    const data = await apiFetch<{
      status?: string
      path?: string
      message?: string
    }>(`/api/debug/upload?filename=${encodeURIComponent(file.name)}`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/octet-stream',
      },
      body: buf,
    })
    if (!data.path) {
      throw new Error(data.message || '上传失败')
    }
    updateField(idx, 'file', `file://${data.path}`)
    pushToast(`已上传 ${file.name}`, 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '上传本地媒体失败', 'error')
  } finally {
    uploadingIdx.value = null
  }
}
</script>

<template>
  <div class="space-y-3">
    <div class="flex flex-wrap gap-1.5">
      <button
        v-for="st in segmentTypes"
        :key="st.type"
        type="button"
        class="md-chip"
        @click="addSegment(st.type)"
      >
        <Plus class="w-3.5 h-3.5 text-md-primary" />
        <span>{{ st.label }}</span>
      </button>
    </div>

    <div
      v-if="modelValue.length === 0"
      class="md-pane-high py-6 text-center md-caption"
    >
      点击上方标签添加消息段
    </div>

    <div v-else class="space-y-2">
      <div
        v-for="(seg, idx) in modelValue"
        :key="idx"
        class="md-pane-high p-3.5 space-y-2.5"
      >
        <div class="flex items-center justify-between">
          <span class="md-badge md-badge-tonal font-mono">
            #{{ idx + 1 }} · {{ seg.type }}
          </span>
          <div class="flex items-center gap-0.5">
            <button
              type="button"
              class="md-icon-btn md-icon-btn-sm"
              :disabled="idx === 0"
              title="上移"
              @click="moveSegment(idx, -1)"
            >
              <ArrowUp class="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              class="md-icon-btn md-icon-btn-sm"
              :disabled="idx === modelValue.length - 1"
              title="下移"
              @click="moveSegment(idx, 1)"
            >
              <ArrowDown class="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              class="md-icon-btn md-icon-btn-sm hover:text-md-error"
              title="删除"
              @click="removeSegment(idx)"
            >
              <Trash2 class="w-3.5 h-3.5" />
            </button>
          </div>
        </div>

        <div
          v-if="Object.keys(seg.data).length > 0"
          class="grid grid-cols-1 sm:grid-cols-2 gap-2.5"
        >
          <div
            v-for="(val, key) in seg.data"
            :key="String(key)"
            class="space-y-1"
            :class="
              String(key) === 'text' ||
              String(key) === 'data' ||
              String(key) === 'content' ||
              isMediaFileField(seg.type, String(key))
                ? 'sm:col-span-2'
                : ''
            "
          >
            <div class="flex items-center justify-between">
              <span class="md-caption font-mono">{{ key }}</span>

              <label
                v-if="isMediaFileField(seg.type, String(key))"
                class="md-badge md-badge-tonal cursor-pointer hover:opacity-90"
              >
                <Upload class="w-3 h-3" />
                <span>{{ uploadingIdx === idx ? '上传中...' : '上传文件' }}</span>
                <input
                  type="file"
                  class="hidden"
                  @change="handleUploadMedia(idx, $event)"
                />
              </label>
            </div>

            <input
              :value="String(val ?? '')"
              type="text"
              class="md-field md-field-sm font-mono"
              @input="
                updateField(idx, String(key), ($event.target as HTMLInputElement).value)
              "
            />
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
