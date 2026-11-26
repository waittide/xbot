<script setup lang="ts">
import { ref, watch } from 'vue'
import { ChevronDown, ChevronUp } from 'lucide-vue-next'

const props = withDefaults(
  defineProps<{
    modelValue: number | string
    min?: number
    max?: number
    step?: number
    size?: 'md' | 'sm'
    placeholder?: string
    disabled?: boolean
    allowEmpty?: boolean
  }>(),
  {
    min: undefined,
    max: undefined,
    step: 1,
    size: 'md',
    placeholder: '',
    disabled: false,
    allowEmpty: false,
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: number]
  'update:textValue': [value: string]
}>()

const draft = ref(String(props.modelValue ?? ''))
const focused = ref(false)

watch(
  () => props.modelValue,
  (val) => {
    if (!focused.value) {
      draft.value = val === undefined || val === null ? '' : String(val)
    }
  },
)

function clampNumber(n: number): number {
  let out = n
  if (props.min !== undefined && out < props.min) out = props.min
  if (props.max !== undefined && out > props.max) out = props.max
  return out
}

function commitValue(raw: string, clamp = false) {
  const cleaned = raw.trim()
  if (!cleaned) {
    if (props.allowEmpty) {
      emit('update:textValue', '')
      return
    }
    if (clamp) {
      const fallback = clampNumber(props.min ?? 0)
      draft.value = String(fallback)
      emit('update:modelValue', fallback)
      emit('update:textValue', String(fallback))
    }
    return
  }

  const parsed = Number.parseInt(cleaned, 10)
  if (!Number.isFinite(parsed)) {
    if (clamp) {
      draft.value = String(props.modelValue ?? '')
    }
    return
  }

  const finalNum = clamp ? clampNumber(parsed) : parsed
  if (clamp) {
    draft.value = String(finalNum)
  }
  emit('update:modelValue', finalNum)
  emit('update:textValue', String(finalNum))
}

function onInput(ev: Event) {
  const raw = (ev.target as HTMLInputElement).value
  draft.value = raw
  commitValue(raw, false)
}

function onBlur() {
  focused.value = false
  commitValue(draft.value, true)
}

function stepBy(deltaFactor: 1 | -1) {
  if (props.disabled) return
  const current = Number.parseInt(draft.value.trim(), 10)
  const base = Number.isFinite(current) ? current : (props.min ?? 0)
  const next = clampNumber(base + deltaFactor * props.step)
  draft.value = String(next)
  emit('update:modelValue', next)
  emit('update:textValue', String(next))
}

function onKeydown(ev: KeyboardEvent) {
  if (ev.key === 'ArrowUp') {
    ev.preventDefault()
    stepBy(1)
  } else if (ev.key === 'ArrowDown') {
    ev.preventDefault()
    stepBy(-1)
  }
}
</script>

<template>
  <div
    class="md-number-field"
    :class="[
      size === 'sm' ? 'md-number-field-sm' : '',
      focused ? 'md-number-field-focused' : '',
      disabled ? 'opacity-50 cursor-not-allowed' : '',
    ]"
  >
    <input
      :value="draft"
      type="text"
      inputmode="numeric"
      :placeholder="placeholder"
      :disabled="disabled"
      class="md-number-input font-mono tabular-nums"
      @focus="focused = true"
      @blur="onBlur"
      @input="onInput"
      @keydown="onKeydown"
    />
    <div class="md-number-stepper">
      <button
        type="button"
        tabindex="-1"
        class="md-number-step-btn"
        title="增加"
        :disabled="disabled || (max !== undefined && Number(draft) >= max)"
        @click="stepBy(1)"
      >
        <ChevronUp class="w-3 h-3" />
      </button>
      <button
        type="button"
        tabindex="-1"
        class="md-number-step-btn border-t border-md-outline-variant/50"
        title="减少"
        :disabled="disabled || (min !== undefined && Number(draft) <= min)"
        @click="stepBy(-1)"
      >
        <ChevronDown class="w-3 h-3" />
      </button>
    </div>
  </div>
</template>
