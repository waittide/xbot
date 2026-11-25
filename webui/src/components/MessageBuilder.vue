<script setup lang="ts">
import { ref } from 'vue'
import { Plus, Trash2, ArrowUp, ArrowDown, Upload } from 'lucide-vue-next'
import { getStoredToken } from '../api/client'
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
  { type: 'json', label: 'JSON卡片' },
  { type: 'poke', label: '戳一戳' },
  { type: 'dice', label: '骰子' },
  { type: 'rps', label: '猜拳' },
  { type: 'node', label: '转发节点' },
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
    const resp = await fetch(
      `/api/debug/upload?filename=${encodeURIComponent(file.name)}`,
      {
        method: 'POST',
        headers: {
          'X-SnowLuma-Token': getStoredToken(),
          'Content-Type': 'application/octet-stream',
        },
        body: buf,
      },
    )
    const data = (await resp.json()) as {
      status?: string
      path?: string
      message?: string
    }
    if (!resp.ok || !data.path) {
      throw new Error(data.message || '上传失败')
    }
    updateField(idx, 'file', `file://${data.path}`)
    pushToast(`已上传文件并填充路径 (${file.name})`, 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '上传本地媒体失败', 'error')
  } finally {
    uploadingIdx.value = null
  }
}
</script>

<template>
  <div class="space-y-3.5">
    <!-- MD3 Assist Chips Bar -->
    <div class="flex flex-wrap gap-2">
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
      class="md-body-small text-md-on-surface-variant py-6 text-center border border-dashed border-md-outline-variant rounded-2xl"
    >
      点击上方辅助标签（Assist Chips）添加 OneBot v11 消息段
    </div>

    <div class="space-y-2.5">
      <div
        v-for="(seg, idx) in modelValue"
        :key="idx"
        class="md-card-outlined p-3.5 space-y-2.5"
      >
        <div class="flex items-center justify-between">
          <span
            class="px-2.5 py-0.5 rounded-full md-label-medium font-mono bg-md-primary-container text-md-on-primary-container"
          >
            #{{ idx + 1 }} · {{ seg.type }}
          </span>
          <div class="flex items-center gap-0.5">
            <button
              type="button"
              class="md-icon-btn !w-8 !h-8"
              :disabled="idx === 0"
              title="上移"
              @click="moveSegment(idx, -1)"
            >
              <ArrowUp class="w-4 h-4" />
            </button>
            <button
              type="button"
              class="md-icon-btn !w-8 !h-8"
              :disabled="idx === modelValue.length - 1"
              title="下移"
              @click="moveSegment(idx, 1)"
            >
              <ArrowDown class="w-4 h-4" />
            </button>
            <button
              type="button"
              class="md-icon-btn !w-8 !h-8 hover:!text-md-error"
              title="删除该消息段"
              @click="removeSegment(idx)"
            >
              <Trash2 class="w-4 h-4" />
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
              <span class="md-label-medium font-mono text-md-on-surface-variant">
                {{ key }}
              </span>

              <label
                v-if="isMediaFileField(seg.type, String(key))"
                class="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full md-label-small bg-md-secondary-container text-md-on-secondary-container cursor-pointer hover:brightness-95"
              >
                <Upload class="w-3 h-3" />
                <span>{{ uploadingIdx === idx ? '上传中...' : '上传本地文件' }}</span>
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
              class="md-input !py-1.5 !text-xs font-mono"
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
