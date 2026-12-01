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
  Save,
  Settings2,
  TerminalSquare,
  Trash2,
  X,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type {
  AccountSummary,
  ProtocolDescriptor,
  QqSubProtocol,
  UpdateAccountRequest,
} from '../api/types'
import MdDialog from '../components/MdDialog.vue'
import MdPasswordField from '../components/MdPasswordField.vue'
import MdSelect, { type SelectOption } from '../components/MdSelect.vue'
import QqLoginDialog from '../components/QqLoginDialog.vue'
import TelegramLoginDialog from '../components/TelegramLoginDialog.vue'
import {
  appStore,
  ensureAccountsLoaded,
  ensureGlobalSettingsLoaded,
  pushToast,
  refreshAccountsAndConnections,
} from '../stores/app'
import { botStatusBadge, formatDateTime, formatFullDateTime } from '../utils/format'

const route = useRoute()
const router = useRouter()

const filterProtocol = ref('all')
const busyBotId = ref<string | null>(null)
const createOpen = ref(false)
const creating = ref(false)
const createForm = reactive({
  protocol: 'qq',
  botIdInput: '',
  nickname: '',
  autoConnect: true,
})
const formSettings = reactive<Record<string, string>>({})

const qqReloginTarget = ref<AccountSummary | null>(null)
const tgReloginTarget = ref<AccountSummary | null>(null)
const editTarget = ref<AccountSummary | null>(null)
const savingEdit = ref(false)
const editForm = reactive({
  nickname: '',
  autoConnect: true,
})
const editSettings = reactive<Record<string, string>>({})
const editQq = reactive({
  subProtocol: 'Linux' as QqSubProtocol,
  deviceName: 'XBot-Linux',
  signServerUrl: '',
  signServerToken: '',
  clearSignServerToken: false,
  useIpv6: false,
})
const deleteTarget = ref<AccountSummary | null>(null)
const deleting = ref(false)

const QQ_SUB_PROTOCOLS: Array<{ id: QqSubProtocol; label: string }> = [
  { id: 'Linux', label: 'Linux' },
  { id: 'MacOs', label: 'macOS' },
  { id: 'Windows', label: 'Windows' },
]

const editProtocol = computed<ProtocolDescriptor | undefined>(() =>
  editTarget.value
    ? appStore.protocols.find((p) => p.id === editTarget.value?.protocol)
    : undefined,
)

const effectiveGlobalSignUrl = computed(
  () => appStore.globalSettings?.qq.effectiveSignServerUrl || 'http://127.0.0.1:13006/api/sign',
)

const editQqHasSavedToken = computed(() => {
  const saved = editTarget.value?.settings
  if (!saved || saved.signServerToken !== '[REDACTED]' || editQq.clearSignServerToken) {
    return false
  }
  const savedUrl = typeof saved.signServerUrl === 'string' ? saved.signServerUrl.trim() : ''
  return editQq.signServerUrl.trim() === savedUrl
})

const protocolCounts = computed(() => {
  const counts: Record<string, number> = {}
  for (const acc of appStore.accounts) {
    counts[acc.protocol] = (counts[acc.protocol] || 0) + 1
  }
  return counts
})

const selectedProtocol = computed<ProtocolDescriptor | undefined>(() =>
  appStore.protocols.find((p) => p.id === createForm.protocol),
)

const protocolFilterOptions = computed<SelectOption[]>(() => [
  { value: 'all', label: `全部协议 (${appStore.accounts.length})` },
  ...appStore.protocols.map((p) => ({
    value: p.id,
    label: `${p.displayName} (${protocolCounts.value[p.id] || 0})`,
  })),
])

const protocolCreateOptions = computed<SelectOption[]>(() =>
  appStore.protocols.map((p) => ({
    value: p.id,
    label: p.displayName,
    badge: p.implemented ? p.badge || undefined : '开发中',
    badgeClass: p.implemented ? 'md-badge-tonal' : 'md-badge-warn',
  })),
)

const nicknamePlaceholder = computed(() => {
  const proto = selectedProtocol.value
  if (!proto) return '例如 Bot-1'
  const prefix = proto.id[0]!.toUpperCase() + proto.id.slice(1)
  return `例如 ${prefix}-${(protocolCounts.value[proto.id] || 0) + 1}`
})

const filteredAccounts = computed(() =>
  filterProtocol.value === 'all'
    ? appStore.accounts
    : appStore.accounts.filter((a) => a.protocol === filterProtocol.value),
)

function syncProtocolDefaults(protoId: string) {
  for (const k of Object.keys(formSettings)) delete formSettings[k]
  const proto = appStore.protocols.find((p) => p.id === protoId)
  if (!proto) return
  for (const f of proto.fields) formSettings[f.key] = f.defaultValue || ''
  createForm.autoConnect = Boolean(proto.implemented)
}

watch(() => createForm.protocol, syncProtocolDefaults)

function openCreateDialog(protocolId?: string) {
  const requested = appStore.protocols.find((p) => p.id === protocolId)?.id
  const filtered =
    filterProtocol.value !== 'all'
      ? appStore.protocols.find((p) => p.id === filterProtocol.value)?.id
      : undefined
  const targetProto =
    requested ||
    filtered ||
    appStore.protocols.find((p) => p.implemented && p.id !== 'sandbox')?.id ||
    appStore.protocols[0]?.id ||
    'qq'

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
  const settings: Record<string, unknown> = {}

  for (const f of proto?.fields || []) {
    const val = (formSettings[f.key] || '').trim()
    if (f.required && !val) {
      pushToast(`请填写必填字段：${f.label}`, 'error')
      return
    }
    if (f.fieldType === 'boolean') {
      settings[f.key] = val === 'true' || val === '1'
    } else if (f.fieldType === 'number') {
      if (!val) continue
      const n = Number(val)
      if (!Number.isFinite(n)) {
        pushToast(`字段「${f.label}」必须为有效数字`, 'error')
        return
      }
      settings[f.key] = n
    } else {
      settings[f.key] = val
    }
  }

  let parsedBotId: number | string | undefined
  const rawBotId = createForm.botIdInput.trim()
  if (rawBotId) {
    if (!/^[1-9]\d{0,18}$/.test(rawBotId) || BigInt(rawBotId) > BigInt('9223372036854775807')) {
      pushToast('实例 ID 必须为 64 位以内的正整数（留空自动分配）', 'error')
      return
    }
    const asNum = Number(rawBotId)
    parsedBotId = Number.isSafeInteger(asNum) ? asNum : rawBotId
  }

  creating.value = true
  try {
    await apiFetch('/api/accounts', {
      method: 'POST',
      body: JSON.stringify({
        protocol: createForm.protocol,
        botId: parsedBotId,
        nickname: createForm.nickname.trim() || undefined,
        autoConnect: proto && !proto.implemented ? false : createForm.autoConnect,
        settings,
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
    pushToast(`#${acc.botId} ${action === 'connect' ? '已上线' : '已下线'}`, 'success')
  } catch (e) {
    await refreshAccountsAndConnections()
    pushToast(e instanceof Error ? e.message : '切换连接状态失败', 'error')
  } finally {
    busyBotId.value = null
  }
}

function openEditDialog(acc: AccountSummary) {
  editTarget.value = acc
  editForm.nickname = acc.nickname
  editForm.autoConnect = acc.autoConnect

  const saved = acc.settings || {}
  if (acc.protocol === 'qq') {
    const sp = saved.subProtocol
    editQq.subProtocol =
      sp === 'MacOs' || sp === 'Windows' || sp === 'Linux' ? sp : 'Linux'
    editQq.deviceName =
      typeof saved.deviceName === 'string' && saved.deviceName.trim()
        ? saved.deviceName
        : `XBot-${editQq.subProtocol}`
    editQq.signServerUrl =
      typeof saved.signServerUrl === 'string' ? saved.signServerUrl : ''
    editQq.signServerToken = ''
    editQq.clearSignServerToken = false
    editQq.useIpv6 = Boolean(saved.useIpv6)
    void ensureGlobalSettingsLoaded()
  } else {
    for (const k of Object.keys(editSettings)) delete editSettings[k]
    const proto = appStore.protocols.find((p) => p.id === acc.protocol)
    for (const f of proto?.fields || []) {
      const raw = saved[f.key]
      if (f.fieldType === 'password' && raw === '[REDACTED]') {
        editSettings[f.key] = ''
      } else if (raw !== undefined && raw !== null) {
        editSettings[f.key] = String(raw)
      } else {
        editSettings[f.key] = f.defaultValue || ''
      }
    }
  }
}

async function submitEditAccount() {
  const target = editTarget.value
  if (!target) return

  const payload: UpdateAccountRequest = {
    nickname: editForm.nickname.trim() || undefined,
    autoConnect: editProtocol.value && !editProtocol.value.implemented ? false : editForm.autoConnect,
  }

  if (target.protocol === 'qq') {
    const qqSettings: Record<string, unknown> = {
      subProtocol: editQq.subProtocol,
      deviceName: editQq.deviceName.trim() || `XBot-${editQq.subProtocol}`,
      signServerUrl: editQq.signServerUrl.trim(),
      useIpv6: editQq.useIpv6,
    }
    if (editQq.signServerToken.trim()) {
      qqSettings.signServerToken = editQq.signServerToken.trim()
    }
    payload.settings = qqSettings
    payload.clearSignServerToken = editQq.clearSignServerToken
  } else {
    const settings: Record<string, unknown> = {}
    for (const f of editProtocol.value?.fields || []) {
      const val = (editSettings[f.key] || '').trim()
      const hasSavedSecret =
        f.fieldType === 'password' && target.settings?.[f.key] === '[REDACTED]'
      if (f.required && !val && !hasSavedSecret) {
        pushToast(`请填写必填字段：${f.label}`, 'error')
        return
      }
      if (f.fieldType === 'boolean') {
        settings[f.key] = val === 'true' || val === '1'
      } else if (f.fieldType === 'number') {
        if (!val) continue
        const n = Number(val)
        if (!Number.isFinite(n)) {
          pushToast(`字段「${f.label}」必须为有效数字`, 'error')
          return
        }
        settings[f.key] = n
      } else if (f.fieldType === 'password' && !val && hasSavedSecret) {
        // leave omitted so backend preserves stored secret
      } else {
        settings[f.key] = val
      }
    }
    payload.settings = settings
  }

  savingEdit.value = true
  try {
    await apiFetch(`/api/accounts/${target.botId}`, {
      method: 'PUT',
      body: JSON.stringify(payload),
    })
    await refreshAccountsAndConnections()
    editTarget.value = null
    pushToast(`实例 #${target.botId} 配置已保存`, 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '保存实例配置失败', 'error')
  } finally {
    savingEdit.value = false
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

watch(() => route.query.create, (val) => val && consumeCreateQuery())
onMounted(async () => {
  await ensureAccountsLoaded()
  consumeCreateQuery()
})
</script>

<template>
  <div class="space-y-5">
    <div class="flex flex-wrap items-center justify-between gap-2.5">
      <div class="flex items-center gap-2">
        <label for="accounts-protocol-filter" class="md-caption shrink-0">协议</label>
        <MdSelect
          id="accounts-protocol-filter"
          v-model="filterProtocol"
          :options="protocolFilterOptions"
          size="sm"
          class="w-auto min-w-52"
        />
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
        <button type="button" class="md-btn-filled md-btn-sm" @click="openCreateDialog()">
          <Plus class="w-4 h-4" />
          <span>新建实例</span>
        </button>
      </div>
    </div>

    <section v-if="filteredAccounts.length === 0" class="md-pane p-10 text-center space-y-2.5">
      <Bot class="w-9 h-9 text-md-primary mx-auto opacity-80" />
      <div class="md-title">
        {{ filterProtocol === 'all' ? '暂无机器人实例' : '当前协议下暂无实例' }}
      </div>
      <p class="md-caption">
        {{
          filterProtocol === 'all'
            ? '点击右上角「新建实例」，选择目标平台协议完成接入'
            : '可切换筛选条件，或点击右上角「新建实例」添加'
        }}
      </p>
      <div v-if="filterProtocol !== 'all'" class="pt-1">
        <button type="button" class="md-btn-tonal md-btn-sm" @click="filterProtocol = 'all'">
          查看全部实例
        </button>
      </div>
    </section>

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
            class="rounded-xl bg-md-error-container text-md-on-error-container px-3 py-2 flex items-start justify-between gap-2 text-xs"
          >
            <div class="flex items-start gap-2 min-w-0">
              <AlertCircle class="w-3.5 h-3.5 shrink-0 mt-0.5" />
              <span class="break-words leading-relaxed">{{ acc.lastError }}</span>
            </div>
            <span
              v-if="acc.lastErrorAt"
              class="font-mono opacity-80 shrink-0 tabular-nums mt-0.5"
              :title="formatFullDateTime(acc.lastErrorAt)"
            >
              {{ formatDateTime(acc.lastErrorAt) }}
            </span>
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

            <button
              v-if="acc.protocol === 'telegram-user' && acc.status !== 'online'"
              type="button"
              class="md-btn-filled md-btn-sm"
              @click="tgReloginTarget = acc"
            >
              <QrCode class="w-3.5 h-3.5" />
              <span>登录</span>
            </button>
          </div>

          <div class="flex items-center gap-0.5">
            <button
              type="button"
              class="md-icon-btn md-icon-btn-sm"
              title="编辑实例配置"
              @click="openEditDialog(acc)"
            >
              <Settings2 class="w-4 h-4" />
            </button>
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

    <MdDialog
      :open="createOpen"
      size="lg"
      :persistent="creating"
      class="space-y-4"
      @close="createOpen = false"
    >
      <div class="flex items-center justify-between gap-3">
        <h3 class="md-title-lg">新建实例</h3>
        <button type="button" class="md-icon-btn md-icon-btn-sm" title="关闭" @click="createOpen = false">
          <X class="w-4 h-4" />
        </button>
      </div>

      <div class="space-y-2">
        <label for="create-protocol-select" class="md-label text-md-on-surface-variant block">
          选择协议
        </label>
        <MdSelect
          id="create-protocol-select"
          v-model="createForm.protocol"
          :options="protocolCreateOptions"
        />
        <p v-if="selectedProtocol?.summary" class="md-caption leading-relaxed">
          {{ selectedProtocol.summary }}
        </p>
        <div
          v-if="selectedProtocol && !selectedProtocol.implemented"
          class="rounded-xl bg-md-warn-container text-md-on-warn-container px-3.5 py-2.5 flex items-start gap-2 text-xs"
        >
          <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
          <span class="leading-relaxed">
            该协议适配器尚在开发中，当前可预先保存实例与北向网关配置，待适配器就绪后即可连接上线。
          </span>
        </div>
      </div>

      <QqLoginDialog
        v-if="createForm.protocol === 'qq'"
        embedded
        @close="createOpen = false"
        @completed="createOpen = false"
      />

      <TelegramLoginDialog
        v-else-if="createForm.protocol === 'telegram-user'"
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
              :placeholder="nicknamePlaceholder"
              class="md-field"
            />
          </div>
        </div>

        <div
          v-if="selectedProtocol && selectedProtocol.fields.length > 0"
          class="md-pane p-4 space-y-3"
        >
          <div v-for="field in selectedProtocol.fields" :key="field.key" class="space-y-1">
            <label class="md-label flex items-center gap-1">
              <span>{{ field.label }}</span>
              <span v-if="field.required" class="text-md-error">*</span>
            </label>

            <label
              v-if="field.fieldType === 'boolean'"
              class="flex items-center justify-between pt-1 cursor-pointer"
            >
              <span class="md-caption">{{ field.help || field.label }}</span>
              <input
                type="checkbox"
                class="md-switch"
                :checked="formSettings[field.key] === 'true'"
                @change="formSettings[field.key] = ($event.target as HTMLInputElement).checked ? 'true' : 'false'"
              />
            </label>

            <MdPasswordField
              v-else-if="field.fieldType === 'password'"
              :model-value="formSettings[field.key] || ''"
              size="sm"
              mono
              :placeholder="field.placeholder"
              @update:model-value="formSettings[field.key] = $event"
            />

            <input
              v-else
              v-model="formSettings[field.key]"
              type="text"
              :inputmode="field.fieldType === 'number' ? 'numeric' : undefined"
              :placeholder="field.placeholder"
              class="md-field md-field-sm font-mono"
            />

            <p v-if="field.help && field.fieldType !== 'boolean'" class="md-caption">{{ field.help }}</p>
          </div>
        </div>

        <label
          class="md-list-row md-pane"
          :class="selectedProtocol && !selectedProtocol.implemented ? 'opacity-60 cursor-not-allowed' : 'cursor-pointer'"
        >
          <div>
            <div class="md-body font-medium">创建后自动连接</div>
            <div class="md-caption">进程重启时自动恢复该实例连接</div>
          </div>
          <input
            v-model="createForm.autoConnect"
            type="checkbox"
            class="md-switch"
            :disabled="Boolean(selectedProtocol && !selectedProtocol.implemented)"
          />
        </label>

        <div class="flex items-center justify-end gap-2">
          <button type="button" class="md-btn-text" @click="createOpen = false">取消</button>
          <button type="submit" class="md-btn-filled" :disabled="creating">
            {{ creating ? '创建中...' : '创建' }}
          </button>
        </div>
      </form>
    </MdDialog>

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

    <TelegramLoginDialog
      v-if="tgReloginTarget"
      :open="true"
      :preset-bot-id="Number(tgReloginTarget.botId)"
      :preset-nickname="tgReloginTarget.nickname"
      :preset-auto-connect="tgReloginTarget.autoConnect"
      :preset-settings="tgReloginTarget.settings ?? null"
      @close="tgReloginTarget = null"
      @completed="tgReloginTarget = null"
    />

    <MdDialog
      :open="Boolean(editTarget)"
      size="lg"
      :persistent="savingEdit"
      class="space-y-4"
      @close="editTarget = null"
    >
      <template v-if="editTarget">
        <div class="flex items-center justify-between gap-3">
          <div class="min-w-0">
            <h3 class="md-title-lg truncate">编辑实例 #{{ editTarget.botId }}</h3>
            <p class="md-caption truncate">{{ editTarget.protocolName }}</p>
          </div>
          <button
            type="button"
            class="md-icon-btn md-icon-btn-sm"
            title="关闭"
            :disabled="savingEdit"
            @click="editTarget = null"
          >
            <X class="w-4 h-4" />
          </button>
        </div>

        <form class="space-y-4" @submit.prevent="submitEditAccount">
          <div class="space-y-1">
            <label class="md-label text-md-on-surface-variant block">显示昵称</label>
            <input
              v-model="editForm.nickname"
              type="text"
              placeholder="留空保持当前昵称"
              class="md-field"
            />
          </div>

          <div v-if="editTarget.protocol === 'qq'" class="md-pane p-4 space-y-3">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div class="flex items-center gap-2">
                <span class="md-label text-md-on-surface-variant">协议端</span>
                <span
                  class="md-badge"
                  :class="editQq.signServerUrl.trim() ? 'md-badge-tonal' : 'md-badge-neutral'"
                >
                  {{ editQq.signServerUrl.trim() ? '自定义签名' : '跟随全局' }}
                </span>
              </div>
              <div class="md-segmented">
                <button
                  v-for="sp in QQ_SUB_PROTOCOLS"
                  :key="sp.id"
                  type="button"
                  class="md-segmented-item"
                  :class="editQq.subProtocol === sp.id ? 'md-segmented-active' : ''"
                  @click="editQq.subProtocol = sp.id"
                >
                  {{ sp.label }}
                </button>
              </div>
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div class="space-y-1 sm:col-span-2">
                <label class="md-caption block">虚拟设备名称</label>
                <input
                  v-model="editQq.deviceName"
                  type="text"
                  placeholder="XBot-Linux"
                  class="md-field md-field-sm font-mono"
                />
              </div>

              <div class="space-y-1">
                <label class="md-caption block">签名服务 URL（留空使用全局）</label>
                <input
                  v-model="editQq.signServerUrl"
                  type="text"
                  :placeholder="`留空使用全局：${effectiveGlobalSignUrl}`"
                  class="md-field md-field-sm font-mono"
                />
              </div>

              <div class="space-y-1">
                <div class="flex items-center justify-between gap-2">
                  <label class="md-caption block">签名 Token（可选）</label>
                  <button
                    v-if="editTarget.settings?.signServerToken === '[REDACTED]' && !editQq.clearSignServerToken"
                    type="button"
                    class="text-xs text-md-error hover:underline cursor-pointer"
                    @click="
                      editQq.clearSignServerToken = true;
                      editQq.signServerToken = ''
                    "
                  >
                    清除已保存 Token
                  </button>
                  <span v-else-if="editQq.clearSignServerToken" class="text-xs text-md-warn">
                    保存后将清除 Token
                  </span>
                </div>
                <MdPasswordField
                  v-model="editQq.signServerToken"
                  size="sm"
                  mono
                  :placeholder="
                    editQqHasSavedToken
                      ? '已保存，留空不变'
                      : !editQq.signServerUrl.trim() && appStore.globalSettings?.qq.effectiveHasToken
                        ? '留空使用全局 Token'
                        : 'Bearer Token'
                  "
                  @update:model-value="editQq.clearSignServerToken = false"
                />
              </div>
            </div>

            <label class="inline-flex items-center gap-2 cursor-pointer pt-1">
              <input v-model="editQq.useIpv6" type="checkbox" class="md-switch" />
              <span class="md-label">优先 IPv6</span>
            </label>
          </div>

          <div
            v-else-if="editProtocol && editProtocol.fields.length > 0"
            class="md-pane p-4 space-y-3"
          >
            <div v-for="field in editProtocol.fields" :key="field.key" class="space-y-1">
              <label class="md-label flex items-center gap-1">
                <span>{{ field.label }}</span>
                <span v-if="field.required" class="text-md-error">*</span>
              </label>

              <label
                v-if="field.fieldType === 'boolean'"
                class="flex items-center justify-between pt-1 cursor-pointer"
              >
                <span class="md-caption">{{ field.help || field.label }}</span>
                <input
                  type="checkbox"
                  class="md-switch"
                  :checked="editSettings[field.key] === 'true'"
                  @change="editSettings[field.key] = ($event.target as HTMLInputElement).checked ? 'true' : 'false'"
                />
              </label>

              <MdPasswordField
                v-else-if="field.fieldType === 'password'"
                :model-value="editSettings[field.key] || ''"
                size="sm"
                mono
                :placeholder="
                  editTarget.settings?.[field.key] === '[REDACTED]'
                    ? '已保存，留空不变'
                    : field.placeholder
                "
                @update:model-value="editSettings[field.key] = $event"
              />

              <input
                v-else
                v-model="editSettings[field.key]"
                type="text"
                :inputmode="field.fieldType === 'number' ? 'numeric' : undefined"
                :placeholder="field.placeholder"
                class="md-field md-field-sm font-mono"
              />

              <p v-if="field.help && field.fieldType !== 'boolean'" class="md-caption">{{ field.help }}</p>
            </div>
          </div>

          <label
            class="md-list-row md-pane"
            :class="editProtocol && !editProtocol.implemented ? 'opacity-60 cursor-not-allowed' : 'cursor-pointer'"
          >
            <div>
              <div class="md-body font-medium">启动时自动连接</div>
              <div class="md-caption">仅修改该选项不会中断当前在线连接</div>
            </div>
            <input
              v-model="editForm.autoConnect"
              type="checkbox"
              class="md-switch"
              :disabled="Boolean(editProtocol && !editProtocol.implemented)"
            />
          </label>

          <p v-if="editTarget.status === 'online'" class="md-caption px-1">
            仅保存当前实例；若修改了昵称或协议/签名参数，仅会自动重连本实例，不影响其他机器人实例。
          </p>

          <div class="flex items-center justify-end gap-2">
            <button
              type="button"
              class="md-btn-text"
              :disabled="savingEdit"
              @click="editTarget = null"
            >
              取消
            </button>
            <button type="submit" class="md-btn-filled" :disabled="savingEdit">
              <Save class="w-4 h-4" />
              <span>{{ savingEdit ? '保存中...' : '保存实例' }}</span>
            </button>
          </div>
        </form>
      </template>
    </MdDialog>

    <MdDialog
      :open="Boolean(deleteTarget)"
      :persistent="deleting"
      class="space-y-4"
      @close="deleteTarget = null"
    >
      <template v-if="deleteTarget">
        <h3 class="md-title-lg">移除实例？</h3>
        <p class="md-body text-md-on-surface-variant">
          即将停止并移除
          <strong class="text-md-on-surface">{{ deleteTarget.nickname }} (#{{ deleteTarget.botId }})</strong>
          及其网关监听器。
        </p>
        <div class="flex items-center justify-end gap-2">
          <button type="button" class="md-btn-text" :disabled="deleting" @click="deleteTarget = null">
            取消
          </button>
          <button type="button" class="md-btn-danger" :disabled="deleting" @click="confirmDelete">
            {{ deleting ? '移除中...' : '确认移除' }}
          </button>
        </div>
      </template>
    </MdDialog>
  </div>
</template>
