<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import {
  AlertCircle,
  Bot,
  CheckCircle2,
  Layers,
  Network,
  Play,
  Plus,
  PowerOff,
  QrCode,
  RefreshCw,
  TerminalSquare,
  Trash2,
  Wrench,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { AccountSummary, ProtocolDescriptor } from '../api/types'
import QqLoginDialog from '../components/QqLoginDialog.vue'
import {
  appStore,
  pushToast,
  refreshAccountsAndConnections,
} from '../stores/app'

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
  if (!proto.implemented) {
    createForm.autoConnect = false
  } else {
    createForm.autoConnect = true
  }
}

watch(
  () => createForm.protocol,
  (next) => {
    syncProtocolDefaults(next)
  },
)

function openCreateDialog(protocolId?: string) {
  const targetProto =
    protocolId ||
    appStore.protocols[0]?.id ||
    'sandbox'
  createForm.protocol = targetProto
  createForm.botIdInput = ''
  createForm.nickname = ''
  syncProtocolDefaults(targetProto)
  createOpen.value = true
}

function openQqRelogin(acc: AccountSummary) {
  qqReloginTarget.value = acc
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
      pushToast('机器人实例 ID 必须为正整数（留空则自动分配）', 'error')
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
      action === 'connect' ? `实例 #${acc.botId} 已连接上线` : `实例 #${acc.botId} 已断开下线`,
      'success',
    )
  } catch (e) {
    await refreshAccountsAndConnections()
    pushToast(e instanceof Error ? e.message : '切换会话状态失败', 'error')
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
    pushToast(`已移除机器人实例 #${target.botId}`, 'info')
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
    if (val) {
      consumeCreateQuery()
    }
  },
)

onMounted(async () => {
  await refreshAccountsAndConnections()
  consumeCreateQuery()
})
</script>

<template>
  <div class="space-y-6">
    <!-- Top Filter Chips & Action Toolbar -->
    <div class="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
      <div class="flex flex-wrap items-center gap-2">
        <button
          type="button"
          class="md-chip"
          :class="filterProtocol === 'all' ? 'md-chip-selected' : ''"
          @click="filterProtocol = 'all'"
        >
          <span>全部协议 ({{ appStore.accounts.length }})</span>
        </button>
        <button
          v-for="proto in appStore.protocols"
          :key="proto.id"
          type="button"
          class="md-chip"
          :class="filterProtocol === proto.id ? 'md-chip-selected' : ''"
          @click="filterProtocol = proto.id"
        >
          <span>{{ proto.displayName }}</span>
        </button>
      </div>

      <div class="flex items-center gap-2">
        <button
          type="button"
          class="md-icon-btn"
          title="刷新实例列表"
          @click="refreshAccountsAndConnections()"
        >
          <RefreshCw class="w-4 h-4" />
        </button>
        <button
          type="button"
          class="md-btn-filled"
          @click="openCreateDialog()"
        >
          <Plus class="w-4 h-4" />
          <span>新建机器人实例</span>
        </button>
      </div>
    </div>

    <!-- Southbound Protocol Adapters Overview -->
    <section class="grid grid-cols-1 md:grid-cols-2 gap-4">
      <div
        v-for="proto in appStore.protocols"
        :key="proto.id"
        class="md-card-outlined p-5 flex flex-col justify-between gap-4"
      >
        <div class="space-y-2">
          <div class="flex items-center justify-between gap-2">
            <div class="flex items-center gap-2">
              <Layers class="w-4.5 h-4.5 text-md-primary" />
              <span class="md-title-medium">{{ proto.displayName }}</span>
              <code
                class="px-2 py-0.5 rounded-md bg-md-surface-container font-mono text-xs text-md-on-surface-variant"
              >
                {{ proto.id }}
              </code>
            </div>
            <span
              class="px-2.5 py-0.5 rounded-full md-label-small"
              :class="
                proto.implemented
                  ? 'bg-md-primary-container text-md-on-primary-container'
                  : 'bg-md-tertiary-container text-md-on-tertiary-container'
              "
            >
              {{ proto.badge }}
            </span>
          </div>
          <p class="md-body-small text-md-on-surface-variant leading-relaxed">
            {{ proto.summary }}
          </p>
        </div>

        <div class="flex items-center justify-between pt-1">
          <span class="md-label-small text-md-on-surface-variant">
            {{
              proto.fields.length > 0
                ? `声明 ${proto.fields.length} 个协议参数`
                : '零外部凭据，开箱即用'
            }}
          </span>
          <button
            type="button"
            class="md-btn-tonal !h-9 !px-4"
            @click="openCreateDialog(proto.id)"
          >
            <Plus class="w-4 h-4" />
            <span>使用此协议创建</span>
          </button>
        </div>
      </div>
    </section>

    <!-- Accounts Grid -->
    <section v-if="filteredAccounts.length === 0" class="md-card-tonal p-10 text-center space-y-3">
      <Bot class="w-10 h-10 text-md-primary mx-auto opacity-80" />
      <div class="md-title-medium">当前筛选条件下暂无机器人实例</div>
      <p class="md-body-small text-md-on-surface-variant max-w-md mx-auto">
        点击右上角「新建机器人实例」选择南向协议（如本地 Sandbox 仿真器或 QQ NTQQ Linux/PC 协议），每个实例都会自动挂载独立的 OneBot v11 北向网关与 SQLite 消息存储。
      </p>
      <div class="flex flex-wrap items-center justify-center gap-2.5">
        <button type="button" class="md-btn-filled" @click="openCreateDialog('qq')">
          <QrCode class="w-4 h-4" />
          <span>接入 QQ 实例</span>
        </button>
        <button type="button" class="md-btn-tonal" @click="openCreateDialog('sandbox')">
          <Plus class="w-4 h-4" />
          <span>立即创建 Sandbox 实例</span>
        </button>
      </div>
    </section>

    <section v-else class="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-4">
      <div
        v-for="acc in filteredAccounts"
        :key="acc.botId"
        class="md-card-elevated p-5 flex flex-col justify-between gap-4"
      >
        <div class="space-y-3">
          <div class="flex items-start justify-between gap-3">
            <div class="flex items-center gap-3 min-w-0">
              <img
                :src="`/avatar/${acc.botId}`"
                :alt="acc.nickname"
                class="w-12 h-12 rounded-2xl bg-md-secondary-container object-cover shrink-0"
              />
              <div class="min-w-0">
                <h3 class="md-title-medium truncate">{{ acc.nickname }}</h3>
                <div class="md-body-small font-mono text-md-on-surface-variant tabular-nums">
                  Bot ID: {{ acc.botId }}
                </div>
              </div>
            </div>

            <span
              class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full md-label-small shrink-0"
              :class="
                acc.status === 'online'
                  ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                  : acc.status === 'error'
                    ? 'bg-md-error-container text-md-on-error-container'
                    : 'bg-md-surface-container-highest text-md-on-surface-variant'
              "
            >
              <CheckCircle2 v-if="acc.status === 'online'" class="w-3.5 h-3.5" />
              <AlertCircle v-else-if="acc.status === 'error'" class="w-3.5 h-3.5" />
              <Wrench v-else-if="!acc.protocolImplemented" class="w-3.5 h-3.5" />
              <span>
                {{
                  acc.status === 'online'
                    ? '在线'
                    : acc.status === 'error'
                      ? '异常'
                      : acc.protocolImplemented
                        ? '离线'
                        : '待接入实现'
                }}
              </span>
            </span>
          </div>

          <div class="flex flex-wrap items-center gap-2">
            <span
              class="px-2.5 py-0.5 rounded-lg bg-md-secondary-container text-md-on-secondary-container md-label-small"
            >
              {{ acc.protocolName }} ({{ acc.protocol }})
            </span>
            <span
              v-if="acc.autoConnect"
              class="px-2.5 py-0.5 rounded-lg border border-md-outline-variant md-label-small text-md-on-surface-variant"
            >
              自动重连
            </span>
          </div>

          <div
            v-if="acc.lastError"
            class="rounded-xl bg-md-error-container text-md-on-error-container p-3 flex items-start gap-2 md-body-small"
          >
            <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
            <span class="break-words">{{ acc.lastError }}</span>
          </div>
        </div>

        <div class="pt-2 border-t border-md-outline-variant/50 flex flex-wrap items-center justify-between gap-2">
          <div class="flex flex-wrap items-center gap-2">
            <button
              type="button"
              :class="acc.status === 'online' ? 'md-btn-outlined !h-9 !px-3.5' : 'md-btn-tonal !h-9 !px-3.5'"
              :disabled="busyBotId === acc.botId"
              :title="
                acc.protocol === 'qq' && acc.status !== 'online'
                  ? '使用已保存的 Keystore / EasyLogin 快速重连'
                  : undefined
              "
              @click="toggleConnect(acc)"
            >
              <PowerOff v-if="acc.status === 'online'" class="w-4 h-4" />
              <Play v-else class="w-4 h-4" />
              <span>{{ acc.status === 'online' ? '断开会话' : '连接上线' }}</span>
            </button>

            <button
              v-if="acc.protocol === 'qq' && acc.status !== 'online'"
              type="button"
              class="md-btn-filled !h-9 !px-3.5"
              @click="openQqRelogin(acc)"
            >
              <QrCode class="w-4 h-4" />
              <span>扫码 / 重新登录</span>
            </button>
          </div>

          <div class="flex items-center gap-1">
            <button
              type="button"
              class="md-icon-btn !w-9 !h-9"
              title="OneBot 网关配置"
              @click="router.push({ path: '/config', query: { botId: acc.botId } })"
            >
              <Network class="w-4 h-4" />
            </button>
            <button
              type="button"
              class="md-icon-btn !w-9 !h-9"
              title="在调试台打开"
              @click="router.push({ path: '/debug', query: { botId: acc.botId } })"
            >
              <TerminalSquare class="w-4 h-4" />
            </button>
            <button
              type="button"
              class="md-icon-btn !w-9 !h-9 hover:!text-md-error"
              title="移除实例"
              @click="deleteTarget = acc"
            >
              <Trash2 class="w-4 h-4" />
            </button>
          </div>
        </div>
      </div>
    </section>

    <!-- MD3 28px Create Instance Dialog -->
    <div v-if="createOpen" class="md-dialog-scrim" @click="createOpen = false">
      <div
        class="md-dialog !max-w-2xl max-h-[92dvh] overflow-y-auto space-y-5"
        @click.stop
      >
        <div class="space-y-1">
          <h3 class="md-headline-small">新建多协议机器人实例</h3>
          <p class="md-body-small text-md-on-surface-variant">
            选择底层南向协议适配器，XBot 将自动为其分配独立的 OneBot v11 运行时与消息仓库
          </p>
        </div>

        <!-- Protocol Selector -->
        <div class="space-y-2">
          <label class="md-label-large">南向协议适配器</label>
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
            <button
              v-for="proto in appStore.protocols"
              :key="proto.id"
              type="button"
              class="text-left p-3.5 rounded-2xl border transition cursor-pointer space-y-1"
              :class="
                createForm.protocol === proto.id
                  ? 'border-md-primary bg-md-primary-container/45'
                  : 'border-md-outline-variant bg-md-surface-container-lowest hover:border-md-outline'
              "
              @click="createForm.protocol = proto.id"
            >
              <div class="flex items-center justify-between gap-2">
                <span class="md-title-small">{{ proto.displayName }}</span>
                <span class="md-label-small font-mono text-md-primary">
                  {{ proto.badge }}
                </span>
              </div>
              <p class="md-body-small text-md-on-surface-variant line-clamp-2">
                {{ proto.summary }}
              </p>
            </button>
          </div>
        </div>

        <!-- Dedicated QQ (NTQQ Linux/PC) Login Wizard -->
        <QqLoginDialog
          v-if="createForm.protocol === 'qq'"
          embedded
          @close="createOpen = false"
          @completed="createOpen = false"
        />

        <!-- Generic Southbound Protocol Creation Form (e.g. Sandbox) -->
        <form
          v-else
          class="space-y-5"
          @submit.prevent="submitCreateAccount"
        >
          <!-- Common Instance Fields -->
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">
                实例数字 ID（可选，留空自动生成）
              </label>
              <input
                v-model="createForm.botIdInput"
                type="text"
                inputmode="numeric"
                placeholder="例如 10001"
                class="md-input font-mono"
              />
            </div>
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">
                显示昵称（可选）
              </label>
              <input
                v-model="createForm.nickname"
                type="text"
                placeholder="例如 XBot-主号"
                class="md-input"
              />
            </div>
          </div>

          <!-- Dynamic Southbound Protocol Fields -->
          <div
            v-if="selectedProtocol && selectedProtocol.fields.length > 0"
            class="md-card-outlined p-4 space-y-3"
          >
            <div class="md-label-large">
              {{ selectedProtocol.displayName }} 专属参数
            </div>
            <div
              v-for="field in selectedProtocol.fields"
              :key="field.key"
              class="space-y-1"
            >
              <label class="md-label-medium flex items-center gap-1">
                <span>{{ field.label }}</span>
                <span v-if="field.required" class="text-md-error">*</span>
              </label>
              <input
                v-model="formSettings[field.key]"
                :type="field.fieldType === 'password' ? 'password' : 'text'"
                :placeholder="field.placeholder"
                class="md-input font-mono !text-xs"
              />
              <p v-if="field.help" class="md-body-small text-md-on-surface-variant">
                {{ field.help }}
              </p>
            </div>
          </div>

          <label
            class="flex items-center justify-between gap-3 p-3.5 rounded-2xl bg-md-surface-container"
          >
            <div>
              <div class="md-title-small">创建后自动连接上线</div>
              <div class="md-body-small text-md-on-surface-variant">
                进程重启时也将自动恢复该实例的南向协议连接
              </div>
            </div>
            <input v-model="createForm.autoConnect" type="checkbox" class="md-switch" />
          </label>

          <div class="flex items-center justify-end gap-2 pt-1">
            <button type="button" class="md-btn-text" @click="createOpen = false">
              取消
            </button>
            <button type="submit" class="md-btn-filled" :disabled="creating">
              {{ creating ? '创建中...' : '确认创建' }}
            </button>
          </div>
        </form>
      </div>
    </div>

    <!-- Standalone QQ Re-Login / Scan Dialog for Existing Offline/Error QQ Bot -->
    <QqLoginDialog
      v-if="qqReloginTarget"
      :open="true"
      :preset-bot-id="Number(qqReloginTarget.botId)"
      :preset-nickname="qqReloginTarget.nickname"
      @close="qqReloginTarget = null"
      @completed="qqReloginTarget = null"
    />

    <!-- Confirm Delete Dialog -->
    <div v-if="deleteTarget" class="md-dialog-scrim" @click="deleteTarget = null">
      <div class="md-dialog space-y-4" @click.stop>
        <h3 class="md-headline-small">确认移除实例？</h3>
        <p class="md-body-medium text-md-on-surface-variant">
          即将停止并移除实例
          <strong class="text-md-on-surface">{{ deleteTarget.nickname }} (#{{ deleteTarget.botId }})</strong>
          及其 OneBot 网络监听器。
        </p>
        <div class="flex items-center justify-end gap-2">
          <button type="button" class="md-btn-text" @click="deleteTarget = null">
            取消
          </button>
          <button
            type="button"
            class="md-btn-error-tonal !h-10 !px-5"
            :disabled="deleting"
            @click="confirmDelete"
          >
            {{ deleting ? '正在移除...' : '确认移除' }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
