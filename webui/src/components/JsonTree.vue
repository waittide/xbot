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
  <div class="relative rounded-xl border border-border bg-muted/50 overflow-hidden">
    <button
      type="button"
      class="absolute top-2.5 right-2.5 inline-flex items-center gap-1 px-2 py-1 rounded-lg text-xs bg-card/90 border border-border hover:bg-accent transition cursor-pointer"
      @click="copyJson"
    >
      <Check v-if="copied" class="w-3.5 h-3.5 text-emerald-500" />
      <Copy v-else class="w-3.5 h-3.5 text-muted-fg" />
      <span>{{ copied ? '已复制' : '复制' }}</span>
    </button>
    <pre
      class="p-3.5 text-xs font-mono leading-relaxed overflow-auto tabular-nums"
      :style="{ maxHeight: maxHeight || '420px' }"
    >{{ formatted }}</pre>
  </div>
</template>
