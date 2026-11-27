<script setup lang="ts" generic="T extends string = string">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { Check, ChevronDown } from 'lucide-vue-next'

export interface SelectOption<V extends string = string> {
  value: V
  label: string
  badge?: string
  badgeClass?: string
  disabled?: boolean
}

defineOptions({ inheritAttrs: false })

const model = defineModel<T>({ required: true })

const props = withDefaults(
  defineProps<{
    options: SelectOption<T>[]
    placeholder?: string
    size?: 'md' | 'sm'
    disabled?: boolean
    mono?: boolean
  }>(),
  { placeholder: '请选择', size: 'md', disabled: false, mono: false },
)

const open = ref(false)
const activeIndex = ref(-1)
const triggerRef = ref<HTMLButtonElement | null>(null)
const menuRef = ref<HTMLDivElement | null>(null)
const menuStyle = ref<Record<string, string>>({})

const selected = computed(() => props.options.find((o) => o.value === model.value))

function updatePosition() {
  const el = triggerRef.value
  if (!el) return
  const r = el.getBoundingClientRect()
  const vw = window.innerWidth
  const vh = window.innerHeight
  if (r.bottom < 0 || r.top > vh) {
    open.value = false
    return
  }
  const below = vh - r.bottom - 8
  const above = r.top - 8
  const up = below < 180 && above > below
  const minW = Math.min(Math.max(r.width, 136), vw - 16)
  const left = Math.min(Math.max(8, r.left), Math.max(8, vw - minW - 8))
  menuStyle.value = {
    left: `${left}px`,
    minWidth: `${minW}px`,
    maxWidth: 'calc(100vw - 16px)',
    maxHeight: `${Math.min(280, Math.max(120, up ? above : below))}px`,
    ...(up ? { bottom: `${vh - r.top + 4}px` } : { top: `${r.bottom + 4}px` }),
  }
}

function openMenu() {
  if (props.disabled || !props.options.length) return
  const idx = props.options.findIndex((o) => o.value === model.value && !o.disabled)
  activeIndex.value = idx >= 0 ? idx : props.options.findIndex((o) => !o.disabled)
  updatePosition()
  open.value = true
}

function choose(opt: SelectOption<T>) {
  if (opt.disabled) return
  model.value = opt.value
  open.value = false
  triggerRef.value?.focus()
}

function onKeydown(ev: KeyboardEvent) {
  if (props.disabled) return
  if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') {
    ev.preventDefault()
    if (!open.value) return openMenu()
    const dir = ev.key === 'ArrowDown' ? 1 : -1
    const len = props.options.length
    for (let i = 1; i <= len; i++) {
      const next = (activeIndex.value + dir * i + len) % len
      if (!props.options[next]?.disabled) {
        activeIndex.value = next
        menuRef.value
          ?.querySelector<HTMLElement>(`[data-idx="${next}"]`)
          ?.scrollIntoView({ block: 'nearest' })
        break
      }
    }
  } else if (ev.key === 'Enter' || ev.key === ' ') {
    ev.preventDefault()
    if (!open.value) openMenu()
    else if (props.options[activeIndex.value]) choose(props.options[activeIndex.value]!)
  }
}

function onPointerDown(ev: PointerEvent) {
  const t = ev.target as Node | null
  if (t && !triggerRef.value?.contains(t) && !menuRef.value?.contains(t)) open.value = false
}

function onEsc(ev: KeyboardEvent) {
  if (ev.key === 'Escape' && open.value) {
    ev.preventDefault()
    ev.stopPropagation()
    open.value = false
    triggerRef.value?.focus()
  }
}

function onScroll(ev: Event) {
  if (open.value && !(ev.target instanceof Node && menuRef.value?.contains(ev.target))) {
    updatePosition()
  }
}

function toggleListeners(bind: boolean) {
  const fn = bind ? window.addEventListener : window.removeEventListener
  fn('pointerdown', onPointerDown, true)
  fn('keydown', onEsc, true)
  fn('resize', updatePosition)
  fn('scroll', onScroll, true)
}

watch(open, toggleListeners)
onBeforeUnmount(() => toggleListeners(false))
</script>

<template>
  <button
    ref="triggerRef"
    type="button"
    role="combobox"
    v-bind="$attrs"
    :aria-expanded="open"
    :disabled="disabled"
    class="md-select-trigger"
    :class="[
      size === 'sm' && 'md-select-trigger-sm',
      open && 'md-select-trigger-open',
      mono && 'font-mono',
    ]"
    @click="open ? (open = false) : openMenu()"
    @keydown="onKeydown"
  >
    <span class="flex items-center gap-2 min-w-0 flex-1 text-left">
      <span class="truncate" :class="!selected && 'text-md-on-surface-variant'">
        {{ selected ? selected.label : placeholder }}
      </span>
      <span
        v-if="selected?.badge"
        class="md-badge shrink-0"
        :class="selected.badgeClass || 'md-badge-tonal'"
      >
        {{ selected.badge }}
      </span>
    </span>
    <ChevronDown
      class="w-4 h-4 text-md-on-surface-variant shrink-0 transition-transform duration-150"
      :class="open && 'rotate-180 text-md-primary'"
    />
  </button>

  <Teleport to="body">
    <div
      v-if="open"
      ref="menuRef"
      role="listbox"
      class="md-select-menu"
      :class="mono && 'font-mono'"
      :style="menuStyle"
    >
      <button
        v-for="(opt, idx) in options"
        :key="opt.value"
        type="button"
        role="option"
        :data-idx="idx"
        :aria-selected="opt.value === model"
        :disabled="opt.disabled"
        class="md-select-option"
        :class="[
          opt.value === model && 'md-select-option-selected',
          idx === activeIndex && opt.value !== model && 'md-select-option-active',
        ]"
        @mouseenter="activeIndex = idx"
        @click="choose(opt)"
      >
        <span class="flex items-center gap-2 min-w-0 flex-1 text-left">
          <span class="truncate">{{ opt.label }}</span>
          <span
            v-if="opt.badge"
            class="md-badge shrink-0 font-sans"
            :class="opt.badgeClass || 'md-badge-tonal'"
          >
            {{ opt.badge }}
          </span>
        </span>
        <Check v-if="opt.value === model" class="w-4 h-4 text-md-primary shrink-0" />
      </button>
    </div>
  </Teleport>
</template>
