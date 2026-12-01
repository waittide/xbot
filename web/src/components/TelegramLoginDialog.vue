<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import {
  CheckCircle2,
  ChevronDown,
  KeyRound,
  Loader2,
  Phone,
  Plus,
  QrCode,
  RefreshCw,
  ShieldCheck,
  X,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { AccountSummary } from '../api/types'
import {
  appStore,
  ensureGlobalSettingsLoaded,
  pushToast,
  refreshAccountsAndConnections,
} from '../stores/app'
import MdDialog from './MdDialog.vue'
import MdPasswordField from './MdPasswordField.vue'

type TgLoginMode = 'qrcode' | 'phone' | 'offline'

interface TgQrStartResp {
  success?: boolean
  sessionId: string
  qrUrl: string
  qrSvg: string
  expiresIn: number
  message?: string
}

interface TgStepResp {
  success?: boolean
  sessionId?: string
  state: string
  userId?: number
  nickname?: string
  message?: string
  passwordHint?: string
  qrUrl?: string
  qrSvg?: string
  account?: AccountSummary
}

const props = withDefaults(
  defineProps<{
    open?: boolean
    embedded?: boolean
    presetBotId?: number | null
    presetNickname?: string
    presetAutoConnect?: boolean
    presetSettings?: Record<string, unknown> | null
  }>(),
  {
    open: true,
    embedded: false,
    presetBotId: null,
    presetNickname: '',
    presetAutoConnect: true,
    presetSettings: null,
  },
)

const emit = defineEmits<{
  close: []
  completed: [account: AccountSummary | null]
}>()

const isRelogin = computed(() => Boolean(props.presetBotId && props.presetBotId > 0))
const activeMode = ref<TgLoginMode>('qrcode')
const showAdvanced = ref(false)

const form = reactive({
  nickname: '',
  autoConnect: true,
  apiId: '',
  apiHash: '',
  proxyUrl: '',
  deviceModel: 'XBot',
  offlineBotId: '',
})

// QR state
const qrSessionId = ref('')
const qrSvg = ref('')
const qrState = ref<'idle' | 'loading' | 'waitingForScan' | 'waitingForPassword' | 'confirmed' | 'expired' | 'failed'>('idle')
const qrMessage = ref('')
let qrPollTimer: number | null = null
let qrPolling = false

// Phone state
const phone = ref('')
const code = ref('')
const phoneSessionId = ref('')
const phoneStep = ref<'inputPhone' | 'inputCode' | 'inputPassword' | 'confirmed'>('inputPhone')
const phoneMessage = ref('')
const submitting = ref(false)

// Shared 2FA password state
const active2faSessionId = ref('')
const twoFaPassword = ref('')
const twoFaHint = ref('')
const twoFaMessage = ref('')
const submitting2fa = ref(false)

const globalTg = computed(() => appStore.globalSettings?.telegram)
const hasGlobalApi = computed(() => Boolean(globalTg.value && globalTg.value.effectiveApiId > 0 && globalTg.value.effectiveHasApiHash))

const qrImgSrc = computed(() =>
  qrSvg.value ? `data:image/svg+xml;utf8,${encodeURIComponent(qrSvg.value)}` : '',
)

function stopQrPoll() {
  if (qrPollTimer !== null) {
    window.clearInterval(qrPollTimer)
    qrPollTimer = null
  }
  qrPolling = false
}

function hydrateFromProps() {
  form.nickname = props.presetNickname || ''
  form.autoConnect = props.presetAutoConnect ?? true
  const s = props.presetSettings || {}
  form.apiId = typeof s.apiId === 'number' && s.apiId > 0 ? String(s.apiId) : ''
  form.apiHash = ''
  form.proxyUrl = typeof s.proxyUrl === 'string' ? s.proxyUrl : ''
  form.deviceModel = typeof s.deviceModel === 'string' && s.deviceModel ? s.deviceModel : 'XBot'
  form.offlineBotId = ''
}

function commonPayload() {
  const apiIdNum = Number(form.apiId.trim())
  return {
    botId: props.presetBotId && props.presetBotId > 0 ? props.presetBotId : undefined,
    nickname: form.nickname.trim() || undefined,
    autoConnect: form.autoConnect,
    apiId: Number.isInteger(apiIdNum) && apiIdNum > 0 ? apiIdNum : undefined,
    apiHash: form.apiHash.trim() || undefined,
    proxyUrl: form.proxyUrl.trim() || undefined,
    deviceModel: form.deviceModel.trim() || undefined,
  }
}

async function finishLogin(account?: AccountSummary | null, msg?: string) {
  stopQrPoll()
  pushToast(msg || 'Telegram 个人账号登录成功', 'success')
  await refreshAccountsAndConnections()
  emit('completed', account ?? null)
}

async function startQrLogin() {
  stopQrPoll()
  qrState.value = 'loading'
  qrMessage.value = ''
  qrSvg.value = ''
  active2faSessionId.value = ''
  twoFaPassword.value = ''
  twoFaHint.value = ''
  try {
    const res = await apiFetch<TgQrStartResp>('/api/accounts/telegram/qrcode/start', {
      method: 'POST',
      body: JSON.stringify(commonPayload()),
    })
    qrSessionId.value = res.sessionId
    qrSvg.value = res.qrSvg
    qrState.value = 'waitingForScan'
    qrMessage.value = '请打开手机 Telegram → 设置 → 设备 → 关联桌面设备扫描二维码'
    qrPollTimer = window.setInterval(pollQrStatus, 2500)
  } catch (e) {
    qrState.value = 'failed'
    qrMessage.value = e instanceof Error ? e.message : '拉取二维码失败'
  }
}

async function pollQrStatus() {
  if (!qrSessionId.value || qrPolling || qrState.value !== 'waitingForScan') return
  qrPolling = true
  try {
    const res = await apiFetch<TgStepResp>(
      `/api/accounts/telegram/qrcode/${encodeURIComponent(qrSessionId.value)}`,
    )
    if (res.qrSvg) {
      qrSvg.value = res.qrSvg
    }
    if (res.state === 'confirmed') {
      qrState.value = 'confirmed'
      await finishLogin(res.account, res.message)
    } else if (res.state === 'waitingForPassword') {
      stopQrPoll()
      qrState.value = 'waitingForPassword'
      active2faSessionId.value = qrSessionId.value
      twoFaHint.value = res.passwordHint || ''
      twoFaMessage.value = res.message || '请输入两步验证 (2FA) 云密码'
    } else if (res.state === 'expired') {
      stopQrPoll()
      qrState.value = 'expired'
      qrMessage.value = res.message || '二维码已过期，请刷新重试'
    } else if (res.message) {
      qrMessage.value = res.message
    }
  } catch (e) {
    stopQrPoll()
    qrState.value = 'failed'
    qrMessage.value = e instanceof Error ? e.message : '轮询二维码状态失败'
  } finally {
    qrPolling = false
  }
}

async function startPhoneLogin() {
  if (!phone.value.trim()) {
    pushToast('请输入包含区号的完整手机号，如 +8613800138000', 'error')
    return
  }
  submitting.value = true
  phoneMessage.value = ''
  try {
    const res = await apiFetch<TgStepResp>('/api/accounts/telegram/phone/start', {
      method: 'POST',
      body: JSON.stringify({
        phone: phone.value.trim(),
        ...commonPayload(),
      }),
    })
    phoneSessionId.value = res.sessionId || ''
    phoneStep.value = 'inputCode'
    phoneMessage.value = res.message || '验证码已发送，请查看 Telegram 客户端或短信'
    pushToast('登录验证码已发送', 'success')
  } catch (e) {
    phoneMessage.value = e instanceof Error ? e.message : '发送验证码失败'
  } finally {
    submitting.value = false
  }
}

async function submitPhoneCode() {
  if (!phoneSessionId.value || !code.value.trim()) {
    pushToast('请输入验证码', 'error')
    return
  }
  submitting.value = true
  phoneMessage.value = ''
  try {
    const res = await apiFetch<TgStepResp>(
      `/api/accounts/telegram/${encodeURIComponent(phoneSessionId.value)}/code`,
      {
        method: 'POST',
        body: JSON.stringify({ code: code.value.trim() }),
      },
    )
    if (res.state === 'confirmed') {
      phoneStep.value = 'confirmed'
      await finishLogin(res.account, res.message)
    } else if (res.state === 'waitingForPassword') {
      phoneStep.value = 'inputPassword'
      active2faSessionId.value = phoneSessionId.value
      twoFaHint.value = res.passwordHint || ''
      twoFaMessage.value = res.message || '请输入两步验证 (2FA) 云密码'
    } else {
      phoneMessage.value = res.message || '请继续完成验证'
    }
  } catch (e) {
    phoneMessage.value = e instanceof Error ? e.message : '验证码验证失败'
  } finally {
    submitting.value = false
  }
}

async function submit2faPassword() {
  if (!active2faSessionId.value || !twoFaPassword.value) {
    pushToast('请输入两步验证密码', 'error')
    return
  }
  submitting2fa.value = true
  twoFaMessage.value = ''
  try {
    const res = await apiFetch<TgStepResp>(
      `/api/accounts/telegram/${encodeURIComponent(active2faSessionId.value)}/password`,
      {
        method: 'POST',
        body: JSON.stringify({ password: twoFaPassword.value }),
      },
    )
    if (res.state === 'confirmed') {
      twoFaPassword.value = ''
      qrState.value = 'confirmed'
      phoneStep.value = 'confirmed'
      await finishLogin(res.account, res.message)
    } else {
      twoFaPassword.value = ''
      twoFaHint.value = res.passwordHint || twoFaHint.value
      twoFaMessage.value = res.message || '两步验证密码不正确，请重试'
    }
  } catch (e) {
    twoFaMessage.value = e instanceof Error ? e.message : '两步验证失败'
  } finally {
    submitting2fa.value = false
  }
}

async function createOfflineAccount() {
  submitting.value = true
  try {
    const manualId = form.offlineBotId.trim()
    let botId: number | undefined
    if (manualId) {
      const parsed = Number(manualId)
      if (!Number.isInteger(parsed) || parsed <= 0) {
        pushToast('实例 ID 必须是正整数', 'error')
        return
      }
      botId = parsed
    }
    const apiIdNum = Number(form.apiId.trim())
    const res = await apiFetch<{ success?: boolean; account?: AccountSummary }>('/api/accounts', {
      method: 'POST',
      body: JSON.stringify({
        protocol: 'telegram-user',
        botId,
        nickname: form.nickname.trim() || undefined,
        autoConnect: form.autoConnect,
        settings: {
          apiId: Number.isInteger(apiIdNum) && apiIdNum > 0 ? apiIdNum : 0,
          apiHash: form.apiHash.trim(),
          proxyUrl: form.proxyUrl.trim(),
          deviceModel: form.deviceModel.trim() || 'XBot',
        },
      }),
    })
    pushToast('已预建 Telegram 个人号离线实例', 'success')
    await refreshAccountsAndConnections()
    emit('completed', res.account ?? null)
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '创建离线实例失败', 'error')
  } finally {
    submitting.value = false
  }
}

watch(activeMode, (next) => {
  if (next !== 'qrcode') {
    stopQrPoll()
  }
})

onMounted(async () => {
  hydrateFromProps()
  await ensureGlobalSettingsLoaded()
  if (!hasGlobalApi.value) {
    showAdvanced.value = true
  }
})

onBeforeUnmount(() => {
  stopQrPoll()
})
</script>

<template>
  <component
    :is="embedded ? 'div' : MdDialog"
    v-bind="embedded ? {} : { open, size: 'lg' }"
    class="space-y-4"
    @close="emit('close')"
  >
    <div v-if="!embedded" class="flex items-center justify-between">
      <div>
        <h3 class="md-headline">
          {{ isRelogin ? `重新登录 Telegram 个人账号 (#${presetBotId})` : '接入 Telegram 个人账号 (MTProto)' }}
        </h3>
        <p class="md-caption mt-0.5">支持二维码扫码与手机号验证码登录，自动持久化 MTProto 会话</p>
      </div>
      <button type="button" class="md-icon-btn md-icon-btn-sm" @click="emit('close')">
        <X class="w-4 h-4" />
      </button>
    </div>

    <!-- Global API status hint -->
    <div
      class="rounded-xl px-3.5 py-2.5 text-xs flex flex-wrap items-center justify-between gap-2"
      :class="hasGlobalApi ? 'bg-md-surface-container text-md-on-surface-variant' : 'bg-md-warn-container text-md-on-warn-container'"
    >
      <div v-if="hasGlobalApi">
        已继承全局 Telegram API（<span class="font-mono">api_id={{ globalTg?.effectiveApiId }}</span>）
        <span v-if="globalTg?.effectiveProxyUrl" class="ml-1.5">
          · 代理 <span class="font-mono">{{ globalTg.effectiveProxyUrl }}</span>
        </span>
      </div>
      <div v-else>
        尚未配置全局 <code class="font-mono">api_id / api_hash</code>，请先在「系统设置 → Telegram 全局配置」中保存，或在下方高级覆盖中填写。
      </div>
    </div>

    <!-- Mode Tabs -->
    <div class="flex flex-wrap gap-1.5 border-b border-md-outline-variant/50 pb-2.5">
      <button
        type="button"
        class="md-btn-sm"
        :class="activeMode === 'qrcode' ? 'md-btn-tonal' : 'md-btn-text'"
        @click="activeMode = 'qrcode'"
      >
        <QrCode class="w-3.5 h-3.5" />
        <span>二维码扫码</span>
      </button>
      <button
        type="button"
        class="md-btn-sm"
        :class="activeMode === 'phone' ? 'md-btn-tonal' : 'md-btn-text'"
        @click="activeMode = 'phone'"
      >
        <Phone class="w-3.5 h-3.5" />
        <span>手机号验证码</span>
      </button>
      <button
        v-if="!isRelogin"
        type="button"
        class="md-btn-sm"
        :class="activeMode === 'offline' ? 'md-btn-tonal' : 'md-btn-text'"
        @click="activeMode = 'offline'"
      >
        <Plus class="w-3.5 h-3.5" />
        <span>离线预建</span>
      </button>
    </div>

    <!-- Shared 2FA Password Form -->
    <form
      v-if="qrState === 'waitingForPassword' || phoneStep === 'inputPassword'"
      class="md-pane p-4 space-y-3"
      @submit.prevent="submit2faPassword"
    >
      <div class="flex items-center gap-2 text-sm font-medium">
        <ShieldCheck class="w-4 h-4 text-md-primary" />
        <span>两步验证 (2FA) 云密码</span>
      </div>
      <p v-if="twoFaMessage" class="md-caption">{{ twoFaMessage }}</p>
      <p v-if="twoFaHint" class="md-caption">
        密码提示：<span class="font-mono text-md-on-surface">{{ twoFaHint }}</span>
      </p>
      <MdPasswordField
        v-model="twoFaPassword"
        size="sm"
        autocomplete="current-password"
        placeholder="请输入 Telegram 两步验证云密码"
      />
      <div class="flex justify-end gap-2">
        <button
          type="button"
          class="md-btn-text md-btn-sm"
          @click="
            qrState = 'idle';
            phoneStep = 'inputPhone';
            active2faSessionId = ''
          "
        >
          返回
        </button>
        <button type="submit" class="md-btn-filled md-btn-sm" :disabled="submitting2fa">
          <KeyRound class="w-3.5 h-3.5" />
          <span>{{ submitting2fa ? '验证中...' : '提交 2FA 密码' }}</span>
        </button>
      </div>
    </form>

    <!-- Tab 1: QR Login -->
    <div v-else-if="activeMode === 'qrcode'" class="space-y-3">
      <div class="md-pane p-5 flex flex-col items-center justify-center gap-3 text-center">
        <div
          v-if="qrImgSrc && qrState === 'waitingForScan'"
          class="w-48 h-48 rounded-2xl bg-white p-3 shadow-[var(--md-elevation-1)] flex items-center justify-center"
        >
          <img :src="qrImgSrc" alt="Telegram Login QR" class="w-full h-full object-contain" />
        </div>
        <div v-else-if="qrState === 'loading'" class="py-10 flex flex-col items-center gap-2">
          <Loader2 class="w-7 h-7 animate-spin text-md-primary" />
          <span class="md-caption">正在连接 Telegram 数据中心并生成二维码...</span>
        </div>
        <div v-else-if="qrState === 'confirmed'" class="py-8 flex flex-col items-center gap-2 text-md-ok">
          <CheckCircle2 class="w-8 h-8" />
          <span class="md-body font-medium">登录成功</span>
        </div>
        <div v-else class="py-6 space-y-2">
          <QrCode class="w-10 h-10 mx-auto text-md-on-surface-variant opacity-60" />
          <p class="md-caption max-w-sm">
            点击下方按钮拉取 Telegram 登录二维码；手机端扫码确认后会自动完成 DC 迁移与会话持久化。
          </p>
        </div>

        <p
          v-if="qrMessage"
          class="text-xs max-w-md break-words"
          :class="qrState === 'failed' || qrState === 'expired' ? 'text-md-error' : 'text-md-on-surface-variant'"
        >
          {{ qrMessage }}
        </p>

        <button
          type="button"
          class="md-btn-filled md-btn-sm"
          :disabled="qrState === 'loading'"
          @click="startQrLogin"
        >
          <RefreshCw class="w-3.5 h-3.5" :class="{ 'animate-spin': qrState === 'loading' }" />
          <span>{{ qrImgSrc ? '刷新二维码' : '获取登录二维码' }}</span>
        </button>
      </div>
    </div>

    <!-- Tab 2: Phone Code Login -->
    <div v-else-if="activeMode === 'phone'" class="md-pane p-4 space-y-3">
      <form v-if="phoneStep === 'inputPhone'" class="space-y-3" @submit.prevent="startPhoneLogin">
        <div class="space-y-1">
          <label class="md-label block">手机号（含国际区号）</label>
          <input
            v-model="phone"
            type="tel"
            class="md-field font-mono"
            placeholder="+8613800138000"
          />
          <p class="md-caption">Telegram 会优先将 5 位登录验证码发送到你已登录的其他 Telegram 设备。</p>
        </div>
        <p v-if="phoneMessage" class="text-xs text-md-error break-words">{{ phoneMessage }}</p>
        <div class="flex justify-end">
          <button type="submit" class="md-btn-filled md-btn-sm" :disabled="submitting">
            <Phone class="w-3.5 h-3.5" />
            <span>{{ submitting ? '发送中...' : '发送验证码' }}</span>
          </button>
        </div>
      </form>

      <form v-else-if="phoneStep === 'inputCode'" class="space-y-3" @submit.prevent="submitPhoneCode">
        <div class="space-y-1">
          <label class="md-label block">登录验证码</label>
          <input
            v-model="code"
            type="text"
            inputmode="numeric"
            class="md-field font-mono"
            placeholder="例如 12345"
          />
          <p v-if="phoneMessage" class="md-caption break-words">{{ phoneMessage }}</p>
        </div>
        <div class="flex justify-end gap-2">
          <button
            type="button"
            class="md-btn-text md-btn-sm"
            @click="
              phoneStep = 'inputPhone';
              code = ''
            "
          >
            重新输入手机号
          </button>
          <button type="submit" class="md-btn-filled md-btn-sm" :disabled="submitting">
            <span>{{ submitting ? '登录中...' : '确认登录' }}</span>
          </button>
        </div>
      </form>
    </div>

    <!-- Tab 3: Offline Pre-create -->
    <form v-else class="md-pane p-4 space-y-3" @submit.prevent="createOfflineAccount">
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <div class="space-y-1">
          <label class="md-label block">实例 ID（可选）</label>
          <input
            v-model="form.offlineBotId"
            type="text"
            inputmode="numeric"
            class="md-field md-field-sm font-mono"
            placeholder="留空自动分配或填 Telegram User ID"
          />
        </div>
        <div class="space-y-1">
          <label class="md-label block">昵称（可选）</label>
          <input
            v-model="form.nickname"
            type="text"
            class="md-field md-field-sm"
            placeholder="例如 MyTelegram"
          />
        </div>
      </div>
      <div class="flex justify-end">
        <button type="submit" class="md-btn-filled md-btn-sm" :disabled="submitting">
          <Plus class="w-3.5 h-3.5" />
          <span>{{ submitting ? '创建中...' : '创建离线实例' }}</span>
        </button>
      </div>
    </form>

    <!-- Collapsible Advanced Overrides -->
    <div class="md-pane overflow-hidden">
      <button
        type="button"
        class="w-full px-4 py-2.5 flex items-center justify-between text-xs font-medium text-md-on-surface-variant hover:bg-md-surface-container-high/50 cursor-pointer"
        @click="showAdvanced = !showAdvanced"
      >
        <span>高级覆盖参数（api_id / api_hash / SOCKS5 代理 / 昵称）</span>
        <ChevronDown
          class="w-4 h-4 transition-transform"
          :class="{ 'rotate-180': showAdvanced }"
        />
      </button>
      <div v-if="showAdvanced" class="p-4 pt-2 space-y-3 border-t border-md-outline-variant/40">
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <div class="space-y-1">
            <label class="md-caption block">API ID（可选覆盖）</label>
            <input
              v-model="form.apiId"
              type="text"
              inputmode="numeric"
              class="md-field md-field-sm font-mono"
              :placeholder="globalTg?.effectiveApiId ? `默认继承全局：${globalTg.effectiveApiId}` : '例如 2040'"
            />
          </div>
          <div class="space-y-1">
            <label class="md-caption block">API Hash（可选覆盖）</label>
            <MdPasswordField
              v-model="form.apiHash"
              size="sm"
              mono
              :placeholder="globalTg?.effectiveHasApiHash ? '默认继承全局配置' : '从 my.telegram.org 获取'"
            />
          </div>
          <div class="space-y-1">
            <label class="md-caption block">SOCKS5 代理（可选）</label>
            <input
              v-model="form.proxyUrl"
              type="text"
              class="md-field md-field-sm font-mono"
              :placeholder="globalTg?.effectiveProxyUrl || 'socks5://127.0.0.1:1080'"
            />
          </div>
          <div class="space-y-1">
            <label class="md-caption block">设备名 / 显示昵称</label>
            <input
              v-model="form.nickname"
              type="text"
              class="md-field md-field-sm"
              placeholder="留空自动使用 Telegram 账号昵称"
            />
          </div>
        </div>
        <label class="flex items-center justify-between pt-1 cursor-pointer">
          <span class="md-caption">登录后自动保持在线并在重启时自动重连</span>
          <input v-model="form.autoConnect" type="checkbox" class="md-switch" />
        </label>
      </div>
    </div>

    <div v-if="!embedded" class="flex justify-end">
      <button type="button" class="md-btn-text" @click="emit('close')">关闭</button>
    </div>
  </component>
</template>
