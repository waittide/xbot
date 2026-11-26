<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, watch } from 'vue'
import { Check, Palette } from 'lucide-vue-next'

const props = defineProps<{
  modelValue: string
  active?: boolean
}>()

const emit = defineEmits<{
  change: [hex: string]
}>()

const open = ref(false)
const triggerRef = ref<HTMLButtonElement | null>(null)
const popoverRef = ref<HTMLDivElement | null>(null)
const svAreaRef = ref<HTMLDivElement | null>(null)
const hueTrackRef = ref<HTMLDivElement | null>(null)
const popoverStyle = ref<Record<string, string>>({})

const hsv = reactive({ h: 217, s: 0.9, v: 0.82 })
const hexInput = ref('#0b57d0')

function normalizeHex(raw: string): string | null {
  const clean = raw.trim().replace(/^#/, '')
  if (/^[0-9a-fA-F]{3}$/.test(clean)) {
    return (
      '#' +
      clean
        .split('')
        .map((c) => c + c)
        .join('')
        .toLowerCase()
    )
  }
  if (/^[0-9a-fA-F]{6}$/.test(clean)) {
    return '#' + clean.toLowerCase()
  }
  return null
}

function hexToHsv(hex: string): { h: number; s: number; v: number } {
  const norm = normalizeHex(hex) || '#0b57d0'
  const r = Number.parseInt(norm.slice(1, 3), 16) / 255
  const g = Number.parseInt(norm.slice(3, 5), 16) / 255
  const b = Number.parseInt(norm.slice(5, 7), 16) / 255

  const max = Math.max(r, g, b)
  const min = Math.min(r, g, b)
  const d = max - min

  let h = 0
  if (d !== 0) {
    if (max === r) h = ((g - b) / d + (g < b ? 6 : 0)) * 60
    else if (max === g) h = ((b - r) / d + 2) * 60
    else h = ((r - g) / d + 4) * 60
  }
  const s = max === 0 ? 0 : d / max
  return { h, s, v: max }
}

function hsvToHex(h: number, s: number, v: number): string {
  const c = v * s
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1))
  const m = v - c
  let r1 = 0
  let g1 = 0
  let b1 = 0

  if (h < 60) [r1, g1, b1] = [c, x, 0]
  else if (h < 120) [r1, g1, b1] = [x, c, 0]
  else if (h < 180) [r1, g1, b1] = [0, c, x]
  else if (h < 240) [r1, g1, b1] = [0, x, c]
  else if (h < 300) [r1, g1, b1] = [x, 0, c]
  else [r1, g1, b1] = [c, 0, x]

  const toHex = (n: number) =>
    Math.round(Math.min(255, Math.max(0, (n + m) * 255)))
      .toString(16)
      .padStart(2, '0')

  return `#${toHex(r1)}${toHex(g1)}${toHex(b1)}`
}

const currentHex = computed(() => hsvToHex(hsv.h, hsv.s, hsv.v))
const pureHueHex = computed(() => hsvToHex(hsv.h, 1, 1))

function syncFromModel(hex: string) {
  const parsed = hexToHsv(hex)
  hsv.h = parsed.h
  hsv.s = parsed.s
  hsv.v = parsed.v
  hexInput.value = normalizeHex(hex) || '#0b57d0'
}

watch(
  () => props.modelValue,
  (val) => {
    if (!open.value) syncFromModel(val)
  },
  { immediate: true },
)

function updatePosition() {
  const trigger = triggerRef.value
  if (!trigger) return
  const rect = trigger.getBoundingClientRect()
  const vw = window.innerWidth
  const vh = window.innerHeight
  const width = 248
  const left = Math.min(Math.max(8, rect.right - width), Math.max(8, vw - width - 8))
  const openUpward = vh - rect.bottom < 250 && rect.top > 250

  popoverStyle.value = openUpward
    ? { left: `${left}px`, bottom: `${vh - rect.top + 8}px`, width: `${width}px` }
    : { left: `${left}px`, top: `${rect.bottom + 8}px`, width: `${width}px` }
}

function togglePopover() {
  if (open.value) {
    open.value = false
  } else {
    syncFromModel(props.modelValue)
    updatePosition()
    open.value = true
  }
}

function updateSvFromPointer(ev: PointerEvent) {
  const el = svAreaRef.value
  if (!el) return
  const rect = el.getBoundingClientRect()
  const x = Math.min(1, Math.max(0, (ev.clientX - rect.left) / rect.width))
  const y = Math.min(1, Math.max(0, (ev.clientY - rect.top) / rect.height))
  hsv.s = x
  hsv.v = 1 - y
  hexInput.value = currentHex.value
}

function onSvPointerDown(ev: PointerEvent) {
  const el = svAreaRef.value
  if (!el) return
  el.setPointerCapture(ev.pointerId)
  updateSvFromPointer(ev)
  const onMove = (moveEv: PointerEvent) => updateSvFromPointer(moveEv)
  const onUp = () => {
    el.removeEventListener('pointermove', onMove)
    el.removeEventListener('pointerup', onUp)
    emit('change', currentHex.value)
  }
  el.addEventListener('pointermove', onMove)
  el.addEventListener('pointerup', onUp)
}

function updateHueFromPointer(ev: PointerEvent) {
  const el = hueTrackRef.value
  if (!el) return
  const rect = el.getBoundingClientRect()
  const ratio = Math.min(1, Math.max(0, (ev.clientX - rect.left) / rect.width))
  hsv.h = Math.min(359.9, ratio * 360)
  hexInput.value = currentHex.value
}

function onHuePointerDown(ev: PointerEvent) {
  const el = hueTrackRef.value
  if (!el) return
  el.setPointerCapture(ev.pointerId)
  updateHueFromPointer(ev)
  const onMove = (moveEv: PointerEvent) => updateHueFromPointer(moveEv)
  const onUp = () => {
    el.removeEventListener('pointermove', onMove)
    el.removeEventListener('pointerup', onUp)
    emit('change', currentHex.value)
  }
  el.addEventListener('pointermove', onMove)
  el.addEventListener('pointerup', onUp)
}

function submitHexInput() {
  const norm = normalizeHex(hexInput.value)
  if (!norm) {
    hexInput.value = currentHex.value
    return
  }
  syncFromModel(norm)
  emit('change', norm)
}

function onOutsidePointerDown(ev: PointerEvent) {
  const target = ev.target as Node | null
  if (!target) return
  if (triggerRef.value?.contains(target) || popoverRef.value?.contains(target)) {
    return
  }
  open.value = false
}

function onWindowKeydown(ev: KeyboardEvent) {
  if (ev.key === 'Escape' && open.value) {
    ev.preventDefault()
    ev.stopPropagation()
    open.value = false
  }
}

watch(open, (isOpen) => {
  if (isOpen) {
    window.addEventListener('pointerdown', onOutsidePointerDown, true)
    window.addEventListener('keydown', onWindowKeydown, true)
    window.addEventListener('resize', updatePosition)
    window.addEventListener('scroll', updatePosition, true)
  } else {
    window.removeEventListener('pointerdown', onOutsidePointerDown, true)
    window.removeEventListener('keydown', onWindowKeydown, true)
    window.removeEventListener('resize', updatePosition)
    window.removeEventListener('scroll', updatePosition, true)
  }
})

onBeforeUnmount(() => {
  window.removeEventListener('pointerdown', onOutsidePointerDown, true)
  window.removeEventListener('keydown', onWindowKeydown, true)
  window.removeEventListener('resize', updatePosition)
  window.removeEventListener('scroll', updatePosition, true)
})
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
    @click="togglePopover"
  >
    <Check v-if="active" class="w-3.5 h-3.5 text-white drop-shadow-xs" />
    <Palette v-else class="w-3.5 h-3.5 text-md-on-surface-variant" />
  </button>

  <Teleport to="body">
    <div
      v-if="open"
      ref="popoverRef"
      class="fixed z-[70] rounded-2xl bg-md-surface-container-high text-md-on-surface p-3.5 shadow-[var(--md-elevation-3)] border border-md-outline-variant/60 space-y-3"
      :style="popoverStyle"
    >
      <!-- 2D Saturation / Value Canvas -->
      <div
        ref="svAreaRef"
        class="relative h-32 w-full rounded-xl overflow-hidden cursor-crosshair select-none touch-none"
        :style="{ backgroundColor: pureHueHex }"
        @pointerdown="onSvPointerDown"
      >
        <div
          class="absolute inset-0"
          style="background: linear-gradient(to right, #fff, transparent)"
        />
        <div
          class="absolute inset-0"
          style="background: linear-gradient(to top, #000, transparent)"
        />
        <div
          class="absolute w-3.5 h-3.5 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow-sm pointer-events-none"
          :style="{
            left: `${hsv.s * 100}%`,
            top: `${(1 - hsv.v) * 100}%`,
            backgroundColor: currentHex,
          }"
        />
      </div>

      <!-- Custom Hue Slider -->
      <div
        ref="hueTrackRef"
        class="relative h-3.5 w-full rounded-full cursor-pointer select-none touch-none"
        style="background: linear-gradient(to right, #ff0000 0%, #ffff00 17%, #00ff00 33%, #00ffff 50%, #0000ff 67%, #ff00ff 83%, #ff0000 100%)"
        @pointerdown="onHuePointerDown"
      >
        <div
          class="absolute top-1/2 -translate-x-1/2 -translate-y-1/2 w-4 h-4 rounded-full border-2 border-white shadow-sm pointer-events-none"
          :style="{
            left: `${(hsv.h / 360) * 100}%`,
            backgroundColor: pureHueHex,
          }"
        />
      </div>

      <!-- Hex Input & Confirm -->
      <form class="flex items-center gap-2" @submit.prevent="submitHexInput">
        <span
          class="w-6 h-6 rounded-full border border-md-outline-variant shrink-0"
          :style="{ backgroundColor: currentHex }"
        />
        <input
          v-model="hexInput"
          type="text"
          maxlength="7"
          placeholder="#0b57d0"
          class="md-field md-field-sm font-mono flex-1"
          @blur="submitHexInput"
        />
        <button
          type="button"
          class="md-btn-tonal md-btn-sm"
          @click="
            submitHexInput();
            open = false
          "
        >
          确定
        </button>
      </form>
    </div>
  </Teleport>
</template>
