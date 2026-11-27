<script setup lang="ts">
import { ref } from 'vue'
import { ChevronDown, ChevronUp } from 'lucide-vue-next'

const model = defineModel<number>({ required: true })

const props = withDefaults(
  defineProps<{
    min?: number
    max?: number
    step?: number
    size?: 'md' | 'sm'
    disabled?: boolean
  }>(),
  { min: undefined, max: undefined, step: 1, size: 'md', disabled: false },
)

const focused = ref(false)

function clamp(n: number): number {
  if (props.min !== undefined && n < props.min) return props.min
  if (props.max !== undefined && n > props.max) return props.max
  return n
}

function stepBy(dir: 1 | -1) {
  if (props.disabled) return
  model.value = clamp((Number.isFinite(model.value) ? model.value : (props.min ?? 0)) + dir * props.step)
}

function onInput(ev: Event) {
  const parsed = Number.parseInt((ev.target as HTMLInputElement).value.trim(), 10)
  if (Number.isFinite(parsed)) model.value = parsed
}

function onBlur(ev: Event) {
  focused.value = false
  const parsed = Number.parseInt((ev.target as HTMLInputElement).value.trim(), 10)
  const next = clamp(Number.isFinite(parsed) ? parsed : (props.min ?? 0))
  model.value = next
  ;(ev.target as HTMLInputElement).value = String(next)
}
</script>

<template>
  <div
    class="md-number-field"
    :class="[
      size === 'sm' && 'md-number-field-sm',
      focused && 'md-number-field-focused',
      disabled && 'opacity-50 cursor-not-allowed',
    ]"
  >
    <input
      :value="model"
      type="text"
      inputmode="numeric"
      :disabled="disabled"
      class="md-number-input font-mono tabular-nums"
      @focus="focused = true"
      @blur="onBlur"
      @input="onInput"
      @keydown.up.prevent="stepBy(1)"
      @keydown.down.prevent="stepBy(-1)"
    />
    <div class="md-number-stepper">
      <button
        type="button"
        tabindex="-1"
        class="md-number-step-btn"
        :disabled="disabled || (max !== undefined && model >= max)"
        @click="stepBy(1)"
      >
        <ChevronUp class="w-3 h-3" />
      </button>
      <button
        type="button"
        tabindex="-1"
        class="md-number-step-btn border-t border-md-outline-variant/50"
        :disabled="disabled || (min !== undefined && model <= min)"
        @click="stepBy(-1)"
      >
        <ChevronDown class="w-3 h-3" />
      </button>
    </div>
  </div>
</template>
