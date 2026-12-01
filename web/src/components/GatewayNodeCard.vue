<script setup lang="ts">
import { computed } from 'vue'
import { AlertCircle, ChevronDown, ChevronUp, Save, Trash2 } from 'lucide-vue-next'
import type { AdapterRuntimeStatus } from '../api/types'
import { formatAdapterStatus, formatClockTime } from '../utils/format'

const enabled = defineModel<boolean>('enabled', { required: true })

const props = defineProps<{
  name: string
  endpoint: string
  roleBadge?: string
  runtimeStatus?: AdapterRuntimeStatus
  expanded: boolean
  dirty?: boolean
  isNew?: boolean
  saving?: boolean
  disabledSave?: boolean
}>()

const emit = defineEmits<{ toggle: []; remove: []; save: [] }>()

const meta = computed(() => formatAdapterStatus(props.runtimeStatus, enabled.value))
</script>

<template>
  <div>
    <div class="md-list-row">
      <div class="flex items-center gap-3 min-w-0">
        <input v-model="enabled" type="checkbox" class="md-switch" />
        <button type="button" class="text-left min-w-0 cursor-pointer" @click="emit('toggle')">
          <div class="flex flex-wrap items-center gap-2">
            <span class="md-body font-mono font-medium truncate">{{ name }}</span>
            <span v-if="roleBadge" class="md-badge md-badge-neutral font-mono">{{ roleBadge }}</span>
            <span class="md-badge" :class="meta.cls" :title="meta.summary">
              <span class="w-1.5 h-1.5 rounded-full" :class="meta.dotCls" />
              {{ meta.label }}
            </span>
            <span v-if="isNew || dirty" class="md-badge md-badge-warn">
              {{ isNew ? '待保存' : '已修改' }}
            </span>
          </div>
          <div class="md-caption font-mono truncate">{{ endpoint }}</div>
        </button>
      </div>

      <div class="flex items-center gap-1.5 shrink-0">
        <button
          type="button"
          class="md-btn-sm"
          :class="isNew || dirty ? 'md-btn-filled' : 'md-btn-tonal'"
          :disabled="saving || disabledSave"
          title="仅保存并增量重载当前节点（不影响其他运行中的节点）"
          @click="emit('save')"
        >
          <Save class="w-3.5 h-3.5" />
          <span>{{ saving ? '保存中...' : '保存' }}</span>
        </button>
        <button
          type="button"
          class="md-icon-btn md-icon-btn-sm"
          :title="expanded ? '收起配置' : '展开配置'"
          @click="emit('toggle')"
        >
          <ChevronUp v-if="expanded" class="w-4 h-4" />
          <ChevronDown v-else class="w-4 h-4" />
        </button>
        <button
          type="button"
          class="md-icon-btn md-icon-btn-sm hover:text-md-error"
          title="删除节点"
          @click="emit('remove')"
        >
          <Trash2 class="w-4 h-4" />
        </button>
      </div>
    </div>

    <div
      v-if="runtimeStatus?.lastError"
      class="mx-4.5 mb-3 rounded-xl bg-md-error-container/85 text-md-on-error-container px-3 py-2 flex items-start justify-between gap-2 text-xs"
    >
      <div class="flex items-start gap-2 min-w-0">
        <AlertCircle class="w-3.5 h-3.5 shrink-0 mt-0.5" />
        <span class="font-mono break-all leading-relaxed">{{ runtimeStatus.lastError }}</span>
      </div>
      <span v-if="runtimeStatus.lastErrorAt" class="font-mono opacity-80 shrink-0 tabular-nums">
        {{ formatClockTime(runtimeStatus.lastErrorAt) }}
      </span>
    </div>

    <div v-if="expanded" class="px-4.5 pb-4 pt-1 space-y-3">
      <slot />
    </div>
  </div>
</template>
