<script setup lang="ts" generic="T extends string = string">
import {
  computed,
  nextTick,
  onBeforeUnmount,
  ref,
  watch,
} from 'vue'
import { Check, ChevronDown } from 'lucide-vue-next'

export interface SelectOption<V extends string = string> {
  value: V
  label: string
  description?: string
  badge?: string
  badgeClass?: string
  disabled?: boolean
}

defineOptions({
  inheritAttrs: false,
})

const props = withDefaults(
  defineProps<{
    modelValue: T
    options: SelectOption<T>[]
    placeholder?: string
    size?: 'md' | 'sm'
    disabled?: boolean
    mono?: boolean
  }>(),
  {
    placeholder: '请选择',
    size: 'md',
    disabled: false,
    mono: false,
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: T]
}>()

const open = ref(false)
const activeIndex = ref(-1)
const triggerRef = ref<HTMLButtonElement | null>(null)
const menuRef = ref<HTMLDivElement | null>(null)
const menuStyle = ref<Record<string, string>>({})

const selectedOption = computed(() =>
  props.options.find((opt) => opt.value === props.modelValue),
)

function updatePosition() {
  const trigger = triggerRef.value
  if (!trigger) return
  const rect = trigger.getBoundingClientRect()
  const vw = window.innerWidth
  const vh = window.innerHeight

  if (rect.bottom < 0 || rect.top > vh) {
    closeMenu()
    return
  }

  const spaceBelow = vh - rect.bottom - 8
  const spaceAbove = rect.top - 8
  const openUpward = spaceBelow < 180 && spaceAbove > spaceBelow
  const maxHeight = Math.min(280, Math.max(120, openUpward ? spaceAbove : spaceBelow))
  const minWidth = Math.min(Math.max(rect.width, 136), vw - 16)
  const left = Math.min(Math.max(8, rect.left), Math.max(8, vw - minWidth - 8))

  const nextStyle: Record<string, string> = {
    left: `${left}px`,
    minWidth: `${minWidth}px`,
    maxWidth: `calc(100vw - 16px)`,
    maxHeight: `${maxHeight}px`,
  }

  if (openUpward) {
    nextStyle.bottom = `${vh - rect.top + 4}px`
  } else {
    nextStyle.top = `${rect.bottom + 4}px`
  }

  menuStyle.value = nextStyle
}

function scrollActiveIntoView() {
  void nextTick(() => {
    const menu = menuRef.value
    if (!menu || activeIndex.value < 0) return
    const item = menu.querySelector<HTMLElement>(`[data-opt-idx="${activeIndex.value}"]`)
    item?.scrollIntoView({ block: 'nearest' })
  })
}

function openMenu() {
  if (props.disabled || props.options.length === 0) return
  const currentIdx = props.options.findIndex(
    (opt) => opt.value === props.modelValue && !opt.disabled,
  )
  activeIndex.value =
    currentIdx >= 0
      ? currentIdx
      : props.options.findIndex((opt) => !opt.disabled)
  updatePosition()
  open.value = true
  scrollActiveIntoView()
}

function closeMenu() {
  open.value = false
}

function toggleMenu() {
  if (open.value) {
    closeMenu()
  } else {
    openMenu()
  }
}

function selectOption(opt: SelectOption<T>) {
  if (opt.disabled) return
  emit('update:modelValue', opt.value)
  closeMenu()
  triggerRef.value?.focus()
}

function moveActive(delta: number) {
  const len = props.options.length
  if (len === 0) return
  let idx = activeIndex.value
  for (let step = 0; step < len; step += 1) {
    idx = (idx + delta + len) % len
    if (!props.options[idx]?.disabled) {
      activeIndex.value = idx
      scrollActiveIntoView()
      return
    }
  }
}

function onTriggerKeydown(ev: KeyboardEvent) {
  if (props.disabled) return
  if (ev.key === 'ArrowDown') {
    ev.preventDefault()
    if (!open.value) openMenu()
    else moveActive(1)
  } else if (ev.key === 'ArrowUp') {
    ev.preventDefault()
    if (!open.value) openMenu()
    else moveActive(-1)
  } else if (ev.key === 'Enter' || ev.key === ' ') {
    ev.preventDefault()
    if (!open.value) {
      openMenu()
    } else if (activeIndex.value >= 0 && props.options[activeIndex.value]) {
      selectOption(props.options[activeIndex.value]!)
    }
  } else if (ev.key === 'Home' && open.value) {
    ev.preventDefault()
    activeIndex.value = props.options.findIndex((o) => !o.disabled)
    scrollActiveIntoView()
  } else if (ev.key === 'End' && open.value) {
    ev.preventDefault()
    for (let i = props.options.length - 1; i >= 0; i -= 1) {
      if (!props.options[i]?.disabled) {
        activeIndex.value = i
        scrollActiveIntoView()
        break
      }
    }
  }
}

function onOutsidePointerDown(ev: PointerEvent) {
  const target = ev.target as Node | null
  if (!target) return
  if (triggerRef.value?.contains(target) || menuRef.value?.contains(target)) {
    return
  }
  closeMenu()
}

function onWindowKeydown(ev: KeyboardEvent) {
  if (ev.key === 'Escape' && open.value) {
    ev.preventDefault()
    ev.stopPropagation()
    closeMenu()
    triggerRef.value?.focus()
  }
}

function onWindowScroll(ev: Event) {
  if (!open.value) return
  if (menuRef.value && ev.target instanceof Node && menuRef.value.contains(ev.target)) {
    return
  }
  updatePosition()
}

function bindGlobalListeners() {
  window.addEventListener('pointerdown', onOutsidePointerDown, true)
  window.addEventListener('keydown', onWindowKeydown, true)
  window.addEventListener('resize', updatePosition)
  window.addEventListener('scroll', onWindowScroll, true)
}

function unbindGlobalListeners() {
  window.removeEventListener('pointerdown', onOutsidePointerDown, true)
  window.removeEventListener('keydown', onWindowKeydown, true)
  window.removeEventListener('resize', updatePosition)
  window.removeEventListener('scroll', onWindowScroll, true)
}

watch(open, (isOpen) => {
  if (isOpen) {
    bindGlobalListeners()
  } else {
    unbindGlobalListeners()
  }
})

onBeforeUnmount(() => {
  unbindGlobalListeners()
})
</script>

<template>
  <button
    ref="triggerRef"
    type="button"
    role="combobox"
    v-bind="$attrs"
    :aria-expanded="open"
    aria-haspopup="listbox"
    :disabled="disabled"
    class="md-select-trigger"
    :class="[
      size === 'sm' ? 'md-select-trigger-sm' : '',
      open ? 'md-select-trigger-open' : '',
      mono ? 'font-mono' : '',
    ]"
    @click="toggleMenu"
    @keydown="onTriggerKeydown"
  >
    <span class="flex items-center gap-2 min-w-0 flex-1 text-left">
      <span
        class="truncate"
        :class="selectedOption ? '' : 'text-md-on-surface-variant'"
      >
        {{ selectedOption ? selectedOption.label : placeholder }}
      </span>
      <span
        v-if="selectedOption?.badge"
        class="md-badge shrink-0"
        :class="selectedOption.badgeClass || 'md-badge-tonal'"
      >
        {{ selectedOption.badge }}
      </span>
    </span>
    <ChevronDown
      class="w-4 h-4 text-md-on-surface-variant shrink-0 transition-transform duration-150"
      :class="open ? 'rotate-180 text-md-primary' : ''"
    />
  </button>

  <Teleport to="body">
    <div
      v-if="open"
      ref="menuRef"
      role="listbox"
      class="md-select-menu"
      :class="mono ? 'font-mono' : ''"
      :style="menuStyle"
    >
      <button
        v-for="(opt, idx) in options"
        :key="opt.value"
        type="button"
        role="option"
        :data-opt-idx="idx"
        :aria-selected="opt.value === modelValue"
        :disabled="opt.disabled"
        class="md-select-option"
        :class="[
          opt.value === modelValue ? 'md-select-option-selected' : '',
          idx === activeIndex && opt.value !== modelValue ? 'md-select-option-active' : '',
        ]"
        @mouseenter="activeIndex = idx"
        @click="selectOption(opt)"
      >
        <div class="min-w-0 flex-1 text-left">
          <div class="flex items-center gap-2 min-w-0">
            <span class="truncate">{{ opt.label }}</span>
            <span
              v-if="opt.badge"
              class="md-badge shrink-0 font-sans"
              :class="opt.badgeClass || 'md-badge-tonal'"
            >
              {{ opt.badge }}
            </span>
          </div>
          <div
            v-if="opt.description"
            class="md-caption font-sans truncate mt-0.5"
          >
            {{ opt.description }}
          </div>
        </div>
        <Check
          v-if="opt.value === modelValue"
          class="w-4 h-4 text-md-primary shrink-0"
        />
      </button>
    </div>
  </Teleport>
</template>
