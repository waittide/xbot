<script lang="ts">
const openStack: symbol[] = []

function syncBodyScrollLock() {
  if (typeof document === 'undefined') return
  document.body.style.overflow = openStack.length > 0 ? 'hidden' : ''
}
</script>

<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from 'vue'

defineOptions({
  inheritAttrs: false,
})

const props = withDefaults(
  defineProps<{
    open: boolean
    size?: 'md' | 'lg'
    persistent?: boolean
  }>(),
  {
    size: 'md',
    persistent: false,
  },
)

const emit = defineEmits<{
  close: []
}>()

const instanceId = Symbol('MdDialog')
const scrimPointerDown = ref(false)

function onScrimPointerDown(ev: PointerEvent) {
  scrimPointerDown.value = ev.target === ev.currentTarget
}

function onScrimClick(ev: MouseEvent) {
  const shouldClose =
    scrimPointerDown.value && ev.target === ev.currentTarget && !props.persistent
  scrimPointerDown.value = false
  if (shouldClose) {
    emit('close')
  }
}

function onWindowKeydown(ev: KeyboardEvent) {
  if (ev.key !== 'Escape' || !props.open || props.persistent) return
  if (openStack[openStack.length - 1] !== instanceId) return
  ev.preventDefault()
  emit('close')
}

function registerModal() {
  if (!openStack.includes(instanceId)) {
    openStack.push(instanceId)
    syncBodyScrollLock()
    window.addEventListener('keydown', onWindowKeydown)
  }
}

function unregisterModal() {
  const idx = openStack.indexOf(instanceId)
  if (idx !== -1) {
    openStack.splice(idx, 1)
    syncBodyScrollLock()
    window.removeEventListener('keydown', onWindowKeydown)
  }
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      registerModal()
    } else {
      unregisterModal()
    }
  },
  { immediate: true },
)

onBeforeUnmount(() => {
  unregisterModal()
})
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="md-scrim"
      @pointerdown="onScrimPointerDown"
      @click="onScrimClick"
    >
      <div
        role="dialog"
        aria-modal="true"
        v-bind="$attrs"
        class="md-dialog"
        :class="size === 'lg' ? 'md-dialog-lg' : ''"
        @click.stop
      >
        <slot />
      </div>
    </div>
  </Teleport>
</template>
