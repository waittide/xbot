<script lang="ts">
const openStack: symbol[] = []
</script>

<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from 'vue'

defineOptions({ inheritAttrs: false })

const props = withDefaults(
  defineProps<{
    open: boolean
    size?: 'md' | 'lg'
    persistent?: boolean
  }>(),
  { size: 'md', persistent: false },
)

const emit = defineEmits<{ close: [] }>()

const id = Symbol('MdDialog')
const pressedOnScrim = ref(false)

function onKeydown(ev: KeyboardEvent) {
  if (ev.key === 'Escape' && props.open && !props.persistent && openStack.at(-1) === id) {
    ev.preventDefault()
    emit('close')
  }
}

function setMounted(active: boolean) {
  const idx = openStack.indexOf(id)
  if (active && idx === -1) {
    openStack.push(id)
    window.addEventListener('keydown', onKeydown)
  } else if (!active && idx !== -1) {
    openStack.splice(idx, 1)
    window.removeEventListener('keydown', onKeydown)
  }
  if (typeof document !== 'undefined') {
    document.body.style.overflow = openStack.length > 0 ? 'hidden' : ''
  }
}

watch(() => props.open, setMounted, { immediate: true })
onBeforeUnmount(() => setMounted(false))
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="md-scrim"
      @pointerdown="pressedOnScrim = $event.target === $event.currentTarget"
      @click="
        pressedOnScrim && $event.target === $event.currentTarget && !persistent && emit('close');
        pressedOnScrim = false
      "
    >
      <div
        role="dialog"
        aria-modal="true"
        v-bind="$attrs"
        class="md-dialog"
        :class="size === 'lg' && 'md-dialog-lg'"
        @click.stop
      >
        <slot />
      </div>
    </div>
  </Teleport>
</template>
