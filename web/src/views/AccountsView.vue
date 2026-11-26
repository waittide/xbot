<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import {
  AlertCircle,
  Bot,
  Network,
  Play,
  Plus,
  PowerOff,
  QrCode,
  RefreshCw,
  TerminalSquare,
  Trash2,
  X,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { AccountSummary, ProtocolDescriptor } from '../api/types'
import QqLoginDialog from '../components/QqLoginDialog.vue'
import {
  appStore,
  ensureAccountsLoaded,
  pushToast,
  refreshAccountsAndConnections,
} from '../stores/app'
import { botStatusBadge } from '../utils/format'

const route = useRoute()
const router = useRouter()

const filterProtocol = ref<string>('all')
const busyBotId = ref<string | null>(null)

const createOpen = ref(false)
const creating = ref(false)
const createForm = reactive({
  protocol: 'sandbox',
  botIdInput: '',
  nickname: '',
  autoConnect: true,
})
const formSettings = reactive<Record<string, string>>({})

const qqReloginTarget = ref<AccountSummary | null>(null)
const deleteTarget = ref<AccountSummary | null>(null)
const deleting = ref(false)

const selectedProtocol = computed<ProtocolDescriptor | undefined>(() =>
  appStore.protocols.find((p) => p.id === createForm.protocol),
)

const filteredAccounts = computed(() => {
  if (filterProtocol.value === 'all') return appStore.accounts
  return appStore.accounts.filter((a) => a.protocol === filterProtocol.value)
})

function syncProtocolDefaults(protoId: string) {
  for (const k of Object.keys(formSettings)) {
    delete formSettings[k]
  }
  const proto = appStore.protocols.find((p) => p.id === protoId)
  if (!proto) return
  for (const f of proto.fields) {
    formSettings[f.key] = f.defaultValue || ''
  }
  createForm.autoConnect = Boolean(proto.implemented)
}

watch(
  () => createForm.protocol,
  (next) => {
    syncProtocolDefaults(next)
  },
)

function openCreateDialog(protocolId?: string) {
  const targetProto = protocolId || appStore.protocols[0]?.id || 'sandbox'
  createForm.protocol = targetProto
  createForm.botIdInput = ''
  createForm.nickname = ''
  syncProtocolDefaults(targetProto)
  createOpen.value = true
}

function consumeCreateQuery() {
  const target = route.query.create
  if (typeof target === 'string' && target.trim()) {
    openCreateDialog(target.trim())
    const nextQuery = { ...route.query }
    delete nextQuery.create
    void router.replace({ path: route.path, query: nextQuery })
  }
}

async function submitCreateAccount() {
  const proto = selectedProtocol.value
  if (proto) {
    for (const f of proto.fields) {
      if (f.required && !String(formSettings[f.key] || '').trim()) {
        pushToast(`请填写必填字段：${f.label}`, 'error')
        return
      }
    }
  }

  let parsedBotId: number | undefined
  if (createForm.botIdInput.trim()) {
    const num = Number.parseInt(createForm.botIdInput.trim(), 10)
    if (!Number.isFinite(num) || num <= 0) {
      pushToast('实例 ID 必须为正整数（留空自动分配）', 'error')
      return
    }
    parsedBotId = num
  }

  creating.value = true
  try {
    await apiFetch('/api/accounts', {
      method: 'POST',
      body: JSON.stringify({
        protocol: createForm.protocol,
        botId: parsedBotId,
        nickname: createForm.nickname.trim() || undefined,
        autoConnect: createForm.autoConnect,
        settings: { ...formSettings },
      }),
    })
    await refreshAccountsAndConnections()
    createOpen.value = false
    pushToast('机器人实例已创建', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '创建实例失败', 'error')
  } finally {
    creating.value = false
  }
}

async function toggleConnect(acc: AccountSummary) {
  busyBotId.value = acc.botId
  const action = acc.status === 'online' ? 'disconnect' : 'connect'
  try {
    await apiFetch(`/api/accounts/${acc.botId}/${action}`, { method: 'POST' })
    await refreshAccountsAndConnections()
    pushToast(
      action === 'connect' ? `#${acc.botId} 已上线` : `#${acc.botId} 已下线`,
      'success',
    )
  } catch (e) {
    await refreshAccountsAndConnections()
    pushToast(e instanceof Error ? e.message : '切换连接状态失败', 'error')
  } finally {
    busyBotId.value = null
  }
}

async function confirmDelete() {
  if (!deleteTarget.value) return
  const target = deleteTarget.value
  deleting.value = true
  try {
    await apiFetch(`/api/accounts/${target.botId}`, { method: 'DELETE' })
    await refreshAccountsAndConnections()
    pushToast(`已移除 #${target.botId}`, 'info')
    deleteTarget.value = null
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '删除实例失败', 'error')
  } finally {
    deleting.value = false
  }
}

watch(
  () => route.query.create,
  (val) => {
    if (val) consumeCreateQuery()
  },
)

onMounted(async () => {
  await ensureAccountsLoaded()
  consumeCreateQuery()
})
</script>

<template>
  <div class="space-y-5">
    <!-- Filter Chips & Primary Action -->
    <div class="flex flex-wrap items-center justify-between gap-2.5">
      <div class="flex flex-wrap items-center gap-1.5">
        <button
          type="button"
          class="md-chip"
          :class="filterProtocol === 'all' ? 'md-chip-active' : ''"
          @click="filterProtocol = 'all'"
        >
          全部 ({{ appStore.accounts.length }})
        </button>
        <button
          v-for="proto in appStore.protocols"
          :key="proto.id"
          type="button"
          class="md-chip"
          :class="filterProtocol === proto.id ? 'md-chip-active' : ''"
          @click="filterProtocol = proto.id"
        >
          {{ proto.displayName }}
        </button>
      </div>

      <div class="flex items-center gap-1.5">
        <button
          type="button"
          class="md-icon-btn"
          title="刷新列表"
          @click="refreshAccountsAndConnections()"
        >
          <RefreshCw class="w-4 h-4" />
        </button>
        <button
          type="button"
          class="md-btn-filled md-btn-sm"
          @click="openCreateDialog()"
        >
          <Plus class="w-4 h-4" />
          <span>新建实例</span>
        </button>
      </div>
    </div>

    <!-- Empty State -->
    <section v-if="filteredAccounts.length === 0" class="md-pane p-10 text-center space-y-3">
      <Bot class="w-9 h-9 text-md-primary mx-auto opacity-80" />
      <div class="md-title">暂无机器人实例</div>
      <div class="flex flex-wrap items-center justify-center gap-2 pt-1">
        <button type="button" class="md-btn-filled md-btn-sm" @click="openCreateDialog('qq')">
          <QrCode class="w-4 h-4" />
          <span>接入 QQ</span>
        </button>
        <button type="button" class="md-btn-tonal md-btn-sm" @click="openCreateDialog('sandbox')">
          <Plus class="w-4 h-4" />
          <span>新建沙盒</span>
        </button>
      </div>
    </section>

    <!-- Accounts Grid -->
    <section v-else class="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
      <div
        v-for="acc in filteredAccounts"
        :key="acc.botId"
        class="md-pane p-4 flex flex-col justify-between gap-4"
      >
        <div class="space-y-3">
          <div class="flex items-start justify-between gap-3">
            <div class="flex items-center gap-3 min-w-0">
              <img
                :src="`/avatar/${acc.botId}`"
                :alt="acc.nickname"
                class="w-10 h-10 rounded-full bg-md-secondary-container object-cover shrink-0"
              />
              <div class="min-w-0">
                <h3 class="md-title truncate">{{ acc.nickname }}</h3>
                <div class="md-caption font-mono tabular-nums truncate">
                  #{{ acc.botId }} · {{ acc.protocolName }}
                </div>
              </div>
            </div>

            <span
              class="md-badge shrink-0"
              :class="botStatusBadge(acc.status, acc.protocolImplemented).cls"
            >
              <span
                class="w-1.5 h-1.5 rounded-full"
                :class="botStatusBadge(acc.status, acc.protocolImplemented).dotCls"
              />
              {{ botStatusBadge(acc.status, acc.protocolImplemented).label }}
            </span>
          </div>

          <div
            v-if="acc.lastError"
            class="rounded-xl bg-md-error-container text-md-on-error-container px-3 py-2 flex items-start gap-2 text-xs"
          >
            <AlertCircle class="w-3.5 h-3.5 shrink-0 mt-0.5" />
            <span class="break-words leading-relaxed">{{ acc.lastError }}</span>
          </div>
        </div>

        <div class="flex items-center justify-between gap-2 pt-1">
          <div class="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              class="md-btn-sm"
              :class="acc.status === 'online' ? 'md-btn-outlined' : 'md-btn-tonal'"
              :disabled="busyBotId === acc.botId"
              @click="toggleConnect(acc)"
            >
              <PowerOff v-if="acc.status === 'online'" class="w-3.5 h-3.5" />
              <Play v-else class="w-3.5 h-3.5" />
              <span>{{ acc.status === 'online' ? '断开' : '连接' }}</span>
            </button>

            <button
              v-if="acc.protocol === 'qq' && acc.status !== 'online'"
              type="button"
              class="md-btn-filled md-btn-sm"
              @click="qqReloginTarget = acc"
            >
              <QrCode class="w-3.5 h-3.5" />
              <span>扫码</span>
            </button>
          </div>

          <div class="flex items-center gap-0.5">
            <button
              type="button"
              class="md-icon-btn md-icon-btn-sm"
              title="网关配置"
              @click="router.push({ path: '/config', query: { botId: acc.botId } })"
            >
              <Network class="w-4 h-4" />
            </button>
            <button
              type="button"
              class="md-icon-btn md-icon-btn-sm"
              title="调试"
              @click="router.push({ path: '/debug', query: { botId: acc.botId } })"
            >
              <TerminalSquare class="w-4 h-4" />
            </button>
            <button
              type="button"
              class="md-icon-btn md-icon-btn-sm hover:text-md-error"
              title="移除实例"
              @click="deleteTarget = acc"
            >
              <Trash2 class="w-4 h-4" />
            </button>
          </div>
        </div>
      </div>
    </section>

    <!-- Create Instance Dialog -->
    <div v-if="createOpen" class="md-scrim" @click="createOpen = false">
      <div class="md-dialog md-dialog-lg space-y-4" @click.stop>
        <div class="flex items-center justify-between gap-3">
          <h3 class="md-title-lg">新建实例</h3>
          <button
            type="button"
            class="md-icon-btn md-icon-btn-sm"
            title="关闭"
            @click="createOpen = false"
          >
            <X class="w-4 h-4" />
          </button>
        </div>

        <!-- Compact Segmented Protocol Selector -->
        <div class="flex flex-wrap items-center justify-between gap-2">
          <span class="md-label text-md-on-surface-variant">选择协议</span>
          <div class="md-segmented">
            <button
              v-for="proto in appStore.protocols"
              :key="proto.id"
              type="button"
              class="md-segmented-item"
              :class="createForm.protocol === proto.id ? 'md-segmented-active' : ''"
              @click="createForm.protocol = proto.id"
            >
              {{ proto.displayName }}
            </button>
          </div>
        </div>

        <QqLoginDialog
          v-if="createForm.protocol === 'qq'"
          embedded
          @close="createOpen = false"
          @completed="createOpen = false"
        />

        <form v-else class="space-y-4" @submit.prevent="submitCreateAccount">
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div class="space-y-1">
              <label class="md-label text-md-on-surface-variant block">实例 ID（可选）</label>
              <input
                v-model="createForm.botIdInput"
                type="text"
                inputmode="numeric"
                placeholder="留空自动分配"
                class="md-field font-mono"
              />
            </div>
            <div class="space-y-1">
              <label class="md-label text-md-on-surface-variant block">昵称（可选）</label>
              <input
                v-model="createForm.nickname"
                type="text"
                placeholder="例如 Sandbox-1"
                class="md-field"
              />
            </div>
          </div>

          <div
            v-if="selectedProtocol && selectedProtocol.fields.length > 0"
            class="md-pane p-4 space-y-3"
          >
            <div
              v-for="field in selectedProtocol.fields"
              :key="field.key"
              class="space-y-1"
            >
              <label class="md-label flex items-center gap-1">
                <span>{{ field.label }}</span>
                <span v-if="field.required" class="text-md-error">*</span>
              </label>
              <input
                v-model="formSettings[field.key]"
                :type="field.fieldType === 'password' ? 'password' : 'text'"
                :placeholder="field.placeholder"
                class="md-field md-field-sm font-mono"
              />
              <p v-if="field.help" class="md-caption">{{ field.help }}</p>
            </div>
          </div>

          <label class="md-list-row md-pane cursor-pointer">
            <div>
              <div class="md-body font-medium">创建后自动连接</div>
              <div class="md-caption">进程重启时自动恢复该实例连接</div>
            </div>
            <input v-model="createForm.autoConnect" type="checkbox" class="md-switch" />
          </label>

          <div class="flex items-center justify-end gap-2">
            <button type="button" class="md-btn-text" @click="createOpen = false">
              取消
            </button>
            <button type="submit" class="md-btn-filled" :disabled="creating">
              {{ creating ? '创建中...' : '创建' }}
            </button>
          </div>
        </form>
      </div>
    </div>

    <!-- Standalone QQ Re-Login Dialog -->
    <QqLoginDialog
      v-if="qqReloginTarget"
      :open="true"
      :preset-bot-id="Number(qqReloginTarget.botId)"
      :preset-nickname="qqReloginTarget.nickname"
      :preset-auto-connect="qqReloginTarget.autoConnect"
      :preset-settings="qqReloginTarget.settings ?? null"
      @close="qqReloginTarget = null"
      @completed="qqReloginTarget = null"
    />

    <!-- Confirm Delete Dialog -->
    <div v-if="deleteTarget" class="md-scrim" @click="deleteTarget = null">
      <div class="md-dialog space-y-4" @click.stop>
        <h3 class="md-title-lg">移除实例？</h3>
        <p class="md-body text-md-on-surface-variant">
          即将停止并移除
          <strong class="text-md-on-surface">{{ deleteTarget.nickname }} (#{{ deleteTarget.botId }})</strong>
          及其网关监听器。
        </p>
        <div class="flex items-center justify-end gap-2">
          <button type="button" class="md-btn-text" @click="deleteTarget = null">
            取消
          </button>
          <button
            type="button"
            class="md-btn-danger"
            :disabled="deleting"
            @click="confirmDelete"
          >
            {{ deleting ? '移除中...' : '确认移除' }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
