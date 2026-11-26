<script setup lang="ts">
import { ref, watch } from 'vue'
import { Eye, EyeOff } from 'lucide-vue-next'

const props = withDefaults(
  defineProps<{
    modelValue: string
    size?: 'md' | 'sm'
    placeholder?: string
    autocomplete?: string
    mono?: boolean
    disabled?: boolean
  }>(),
  {
    size: 'md',
    placeholder: '',
    autocomplete: 'off',
    mono: false,
    disabled: false,
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: string]
  input: [ev: Event]
}>()

const revealed = ref(false)
const inputRef = ref<HTMLInputElement | null>(null)

watch(
  () => props.modelValue,
  (val) => {
    if (!val) {
      revealed.value = false
    }
  },
)

function onInput(ev: Event) {
  emit('update:modelValue', (ev.target as HTMLInputElement).value)
  emit('input', ev)
}

function focus() {
  inputRef.value?.focus()
}

defineExpose({ focus })
</script>

<template>
  <div class="relative">
    <input
      ref="inputRef"
      :value="modelValue"
      :type="revealed ? 'text' : 'password'"
      :autocomplete="autocomplete"
      :placeholder="placeholder"
      :disabled="disabled"
      class="md-field"
      :class="[
        size === 'sm' ? 'md-field-sm pr-8.5' : 'pr-10',
        mono ? 'font-mono' : '',
      ]"
      @input="onInput"
    />
    <button
      type="button"
      tabindex="-1"
      :disabled="disabled"
      class="md-icon-btn md-icon-btn-sm absolute top-1/2 -translate-y-1/2"
      :class="size === 'sm' ? 'right-1' : 'right-1.5'"
      :title="revealed ? '隐藏内容' : '显示内容'"
      @click="revealed = !revealed"
    >
      <EyeOff v-if="revealed" class="w-3.5 h-3.5" />
      <Eye v-else class="w-3.5 h-3.5" />
    </button>
  </div>
</template>
