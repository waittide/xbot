<script setup lang="ts">
import { computed, ref } from 'vue'
import { Copy, Check } from 'lucide-vue-next'

const props = defineProps<{
  value: unknown
  maxHeight?: string
}>()

const copied = ref(false)

const formatted = computed(() => {
  try {
    return JSON.stringify(props.value, null, 2)
  } catch {
    return String(props.value)
  }
})

async function copyJson() {
  try {
    await navigator.clipboard.writeText(formatted.value)
    copied.value = true
    window.setTimeout(() => {
      copied.value = false
    }, 1500)
  } catch {
    // ignore
  }
}
</script>

<template>
  <div
    class="relative rounded-2xl border border-md-outline-variant bg-md-surface-container-lowest overflow-hidden"
  >
    <button
      type="button"
      class="absolute top-2.5 right-2.5 inline-flex items-center gap-1.5 h-7 px-3 rounded-full md-label-medium bg-md-secondary-container text-md-on-secondary-container hover:brightness-95 transition cursor-pointer"
      @click="copyJson"
    >
      <Check v-if="copied" class="w-3.5 h-3.5" />
      <Copy v-else class="w-3.5 h-3.5" />
      <span>{{ copied ? '已复制' : '复制 JSON' }}</span>
    </button>
    <pre
      class="p-4 pt-5 text-xs font-mono leading-relaxed overflow-auto tabular-nums text-md-on-surface"
      :style="{ maxHeight: maxHeight || '420px' }"
    >{{ formatted }}</pre>
  </div>
</template>
