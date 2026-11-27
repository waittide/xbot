<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from 'vue'
import { Check, Palette } from 'lucide-vue-next'

const props = defineProps<{
  modelValue: string
  active?: boolean
}>()

const emit = defineEmits<{ change: [hex: string] }>()

const extraSwatches = [
  '#b3261e',
  '#00639b',
  '#4f6353',
  '#7d5260',
  '#3f5f90',
  '#5c5f5f',
]

const open = ref(false)
const hexInput = ref(props.modelValue)
const triggerRef = ref<HTMLButtonElement | null>(null)
const popoverRef = ref<HTMLDivElement | null>(null)
const posStyle = ref<Record<string, string>>({})

function normalizeHex(raw: string): string | null {
  const c = raw.trim().replace(/^#/, '')
  if (/^[0-9a-fA-F]{3}$/.test(c)) return '#' + [...c].map((x) => x + x).join('').toLowerCase()
  if (/^[0-9a-fA-F]{6}$/.test(c)) return '#' + c.toLowerCase()
  return null
}

function updatePosition() {
  const r = triggerRef.value?.getBoundingClientRect()
  if (!r) return
  const w = 232
  const left = Math.min(Math.max(8, r.right - w), Math.max(8, window.innerWidth - w - 8))
  posStyle.value = { left: `${left}px`, top: `${r.bottom + 8}px`, width: `${w}px` }
}

function applyHex(raw: string, closeAfter = false) {
  const norm = normalizeHex(raw)
  if (!norm) {
    hexInput.value = props.modelValue
    return
  }
  hexInput.value = norm
  emit('change', norm)
  if (closeAfter) open.value = false
}

function onPointerDown(ev: PointerEvent) {
  const t = ev.target as Node | null
  if (t && !triggerRef.value?.contains(t) && !popoverRef.value?.contains(t)) open.value = false
}

function onEsc(ev: KeyboardEvent) {
  if (ev.key === 'Escape' && open.value) {
    ev.preventDefault()
    ev.stopPropagation()
    open.value = false
  }
}

function toggleListeners(bind: boolean) {
  const fn = bind ? window.addEventListener : window.removeEventListener
  fn('pointerdown', onPointerDown, true)
  fn('keydown', onEsc, true)
  fn('resize', updatePosition)
  fn('scroll', updatePosition, true)
}

watch(open, (v) => {
  if (v) {
    hexInput.value = props.modelValue
    updatePosition()
  }
  toggleListeners(v)
})
onBeforeUnmount(() => toggleListeners(false))
</script>

<template>
  <button
    ref="triggerRef"
    type="button"
    class="w-7 h-7 rounded-full flex items-center justify-center border-2 transition cursor-pointer"
    :class="
      active
        ? 'border-md-on-surface scale-110'
        : 'border-md-outline-variant bg-md-surface-container-highest hover:scale-105'
    "
    :style="active ? { backgroundColor: modelValue } : undefined"
    title="自定义主题色"
    @click="open = !open"
  >
    <Check v-if="active" class="w-3.5 h-3.5 text-white" />
    <Palette v-else class="w-3.5 h-3.5 text-md-on-surface-variant" />
  </button>

  <Teleport to="body">
    <div
      v-if="open"
      ref="popoverRef"
      class="fixed z-[70] rounded-2xl bg-md-surface-container-high text-md-on-surface p-3 shadow-[var(--md-elevation-3)] border border-md-outline-variant/60 space-y-2.5"
      :style="posStyle"
    >
      <div class="flex items-center justify-between gap-1.5">
        <button
          v-for="hex in extraSwatches"
          :key="hex"
          type="button"
          class="w-6 h-6 rounded-full cursor-pointer border border-white/20 hover:scale-110 transition"
          :style="{ backgroundColor: hex }"
          @click="applyHex(hex, true)"
        />
      </div>

      <form class="flex items-center gap-1.5" @submit.prevent="applyHex(hexInput, true)">
        <span
          class="w-6 h-6 rounded-full border border-md-outline-variant shrink-0"
          :style="{ backgroundColor: normalizeHex(hexInput) || modelValue }"
        />
        <input
          v-model="hexInput"
          type="text"
          maxlength="7"
          placeholder="#0b57d0"
          class="md-field md-field-sm font-mono flex-1"
        />
        <button type="submit" class="md-btn-tonal md-btn-sm">确定</button>
      </form>
    </div>
  </Teleport>
</template>
