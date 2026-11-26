<script setup lang="ts">
import { computed } from 'vue'
import { AlertCircle, ChevronDown, ChevronUp, Trash2 } from 'lucide-vue-next'
import type { AdapterRuntimeStatus } from '../api/types'
import { formatAdapterStatus, formatClockTime } from '../utils/format'

const props = defineProps<{
  enabled: boolean
  name: string
  endpoint: string
  roleBadge?: string
  runtimeStatus?: AdapterRuntimeStatus
  expanded: boolean
}>()

const emit = defineEmits<{
  'update:enabled': [value: boolean]
  toggle: []
  remove: []
}>()

const statusMeta = computed(() =>
  formatAdapterStatus(props.runtimeStatus, props.enabled),
)
</script>

<template>
  <div>
    <div class="md-list-row">
      <div class="flex items-center gap-3 min-w-0">
        <input
          :checked="enabled"
          type="checkbox"
          class="md-switch"
          @change="emit('update:enabled', ($event.target as HTMLInputElement).checked)"
        />
        <button
          type="button"
          class="text-left min-w-0 cursor-pointer"
          @click="emit('toggle')"
        >
          <div class="flex flex-wrap items-center gap-2">
            <span class="md-body font-mono font-medium truncate">{{ name }}</span>
            <span v-if="roleBadge" class="md-badge md-badge-neutral font-mono">
              {{ roleBadge }}
            </span>
            <span
              class="md-badge"
              :class="statusMeta.cls"
              :title="statusMeta.summary"
            >
              <span
                class="w-1.5 h-1.5 rounded-full"
                :class="statusMeta.dotCls"
              />
              {{ statusMeta.label }}
            </span>
          </div>
          <div class="md-caption font-mono truncate">{{ endpoint }}</div>
        </button>
      </div>

      <div class="flex items-center gap-1 shrink-0">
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
        <span class="font-mono break-all leading-relaxed">
          {{ runtimeStatus.lastError }}
        </span>
      </div>
      <span
        v-if="runtimeStatus.lastErrorAt"
        class="font-mono opacity-80 shrink-0 tabular-nums"
      >
        {{ formatClockTime(runtimeStatus.lastErrorAt) }}
      </span>
    </div>

    <div v-if="expanded" class="px-4.5 pb-4 pt-1 space-y-3">
      <slot />
    </div>
  </div>
</template>
