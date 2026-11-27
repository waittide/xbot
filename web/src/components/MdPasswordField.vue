<script setup lang="ts">
import { ref, watch } from 'vue'
import { Eye, EyeOff } from 'lucide-vue-next'

const model = defineModel<string>({ required: true })

withDefaults(
  defineProps<{
    size?: 'md' | 'sm'
    placeholder?: string
    autocomplete?: string
    mono?: boolean
    disabled?: boolean
  }>(),
  { size: 'md', placeholder: '', autocomplete: 'off', mono: false, disabled: false },
)

const emit = defineEmits<{ input: [ev: Event] }>()
const revealed = ref(false)

watch(model, (v) => {
  if (!v) revealed.value = false
})
</script>

<template>
  <div class="relative">
    <input
      v-model="model"
      :type="revealed ? 'text' : 'password'"
      :autocomplete="autocomplete"
      :placeholder="placeholder"
      :disabled="disabled"
      class="md-field"
      :class="[size === 'sm' ? 'md-field-sm pr-8.5' : 'pr-10', mono && 'font-mono']"
      @input="emit('input', $event)"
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
