<script setup lang="ts">
import {
  computed,
  nextTick,
  onMounted,
  onUnmounted,
  reactive,
  ref,
  watch,
} from 'vue'
import {
  AlertCircle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  ExternalLink,
  Eye,
  EyeOff,
  Loader2,
  QrCode,
  RefreshCw,
  ShieldAlert,
  X,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type {
  QqPasswordCaptchaRequest,
  QqPasswordStartRequest,
  QqPasswordStepResponse,
  QqPasswordStepState,
  QqQrLoginState,
  QqQrPollResponse,
  QqQrStartRequest,
  QqQrStartResponse,
  QqSubProtocol,
} from '../api/types'
import {
  appStore,
  pushToast,
  refreshAccountsAndConnections,
} from '../stores/app'

const props = withDefaults(
  defineProps<{
    open?: boolean
    embedded?: boolean
    presetBotId?: number | null
    presetNickname?: string
    presetAutoConnect?: boolean | null
    presetSettings?: Record<string, unknown> | null
  }>(),
  {
    open: true,
    embedded: false,
    presetBotId: null,
    presetNickname: '',
    presetAutoConnect: null,
    presetSettings: null,
  },
)

const emit = defineEmits<{
  (e: 'close'): void
  (e: 'completed'): void
}>()

type QqLoginMode = 'qrcode' | 'password' | 'offline'

const DEFAULT_LOCAL_SIGN_URL = 'http://127.0.0.1:13006/api/sign'

const SUB_PROTOCOLS: Array<{ id: QqSubProtocol; label: string }> = [
  { id: 'Linux', label: 'Linux' },
  { id: 'MacOs', label: 'macOS' },
  { id: 'Windows', label: 'Windows' },
]

const activeMode = ref<QqLoginMode>('qrcode')
const showAdvanced = ref(false)
const showSignToken = ref(false)
const signServerUrlInput = ref<HTMLInputElement | null>(null)

const clientOpts = reactive({
  subProtocol: 'Linux' as QqSubProtocol,
  signServerUrl: '',
  signServerToken: '',
  deviceName: 'XBot-Linux',
  useIpv6: false,
  autoConnect: true,
  nickname: '',
  botIdInput: '',
})

// Mode 1: QR Code Login state
const qrLoading = ref(false)
const qrSessionId = ref('')
const qrSvg = ref('')
const qrExpiresIn = ref(120)
const qrState = ref<QqQrLoginState | 'idle'>('idle')
const qrUin = ref<number | undefined>(undefined)
const qrNickname = ref<string | undefined>(undefined)
const qrMessage = ref('')

// Mode 2: Password + Captcha + New-Device QR state
const pwdSubmitting = ref(false)
const showPassword = ref(false)
const pwdForm = reactive({
  uinInput: '',
  password: '',
})
const pwdSessionId = ref('')
const pwdStep = ref<QqPasswordStepState | 'idle'>('idle')
const pwdMessage = ref('')
const captchaUrl = ref('')
const captchaForm = reactive({
  ticket: '',
  randStr: '',
})
const submittingCaptcha = ref(false)
const newDeviceQrSvg = ref('')
const newDeviceVerifyUrl = ref('')

// Mode 3: Offline pre-creation state
const creatingOffline = ref(false)

let qrPollTimer: number | null = null
let pwdPollTimer: number | null = null
let qrPollInFlight = false
let pwdPollInFlight = false
let pollEpoch = 0

function stopAllPolling(): void {
  pollEpoch += 1
  qrPollInFlight = false
  pwdPollInFlight = false
  if (qrPollTimer !== null) {
    window.clearInterval(qrPollTimer)
    qrPollTimer = null
  }
  if (pwdPollTimer !== null) {
    window.clearInterval(pwdPollTimer)
    pwdPollTimer = null
  }
}

function toSafeHttpUrl(raw?: string): string {
  if (!raw) return ''
  try {
    const parsed = new URL(raw)
    if (parsed.protocol === 'https:' || parsed.protocol === 'http:') {
      return parsed.toString()
    }
    return ''
  } catch {
    return ''
  }
}

const safeCaptchaUrl = computed(() => toSafeHttpUrl(captchaUrl.value))
const safeVerifyUrl = computed(() => toSafeHttpUrl(newDeviceVerifyUrl.value))

const qrDataUri = computed(() =>
  qrSvg.value ? `data:image/svg+xml;utf8,${encodeURIComponent(qrSvg.value)}` : '',
)

const newDeviceQrDataUri = computed(() =>
  newDeviceQrSvg.value
    ? `data:image/svg+xml;utf8,${encodeURIComponent(newDeviceQrSvg.value)}`
    : '',
)

const qrTerminal = computed(
  () =>
    qrState.value === 'expired' ||
    qrState.value === 'canceled' ||
    qrState.value === 'error',
)

const hasSavedSignToken = computed(() =>
  Boolean(
    props.presetBotId &&
      props.presetSettings?.signServerToken === '[REDACTED]' &&
      clientOpts.signServerUrl.trim() ===
        (typeof props.presetSettings?.signServerUrl === 'string'
          ? props.presetSettings.signServerUrl.trim()
          : ''),
  ),
)

function isSignServerError(msg: string): boolean {
  if (!msg) return false
  return /sign|签名|sec-sign|sec_sign|wtlogin|SsoKeyExchange|SsoNTLogin|13006|Bearer/i.test(
    msg,
  )
}

const activeWizardError = computed<{ message: string; isSign: boolean } | null>(
  () => {
    if (activeMode.value === 'qrcode' && qrState.value === 'error' && qrMessage.value) {
      return {
        message: qrMessage.value,
        isSign: isSignServerError(qrMessage.value),
      }
    }
    if (
      activeMode.value === 'password' &&
      (pwdStep.value === 'failed' || pwdStep.value === 'expired') &&
      pwdMessage.value
    ) {
      return {
        message: pwdMessage.value,
        isSign: isSignServerError(pwdMessage.value),
      }
    }
    return null
  },
)

function openSignSettings(): void {
  showAdvanced.value = true
  void nextTick(() => {
    signServerUrlInput.value?.focus()
  })
}

const qrStatusBadge = computed(() => {
  switch (qrState.value) {
    case 'waitingForScan':
      return { text: '等待手机 QQ 扫码', cls: 'md-badge-tonal' }
    case 'waitingForConfirm':
      return {
        text: `已扫码 (${qrUin.value ?? ''}${qrNickname.value ? ` · ${qrNickname.value}` : ''})，请在手机确认`,
        cls: 'md-badge-ok',
      }
    case 'confirmed':
      return { text: `登录成功 (${qrUin.value ?? ''})`, cls: 'md-badge-ok' }
    case 'expired':
      return { text: '二维码已过期，点击刷新', cls: 'md-badge-warn' }
    case 'canceled':
      return { text: '已取消授权，点击刷新', cls: 'md-badge-neutral' }
    case 'error':
      return {
        text: isSignServerError(qrMessage.value) ? '签名服务异常' : '获取二维码失败',
        cls: 'md-badge-error',
      }
    default:
      return { text: '准备就绪', cls: 'md-badge-neutral' }
  }
})

function syncProtocolDefaults(): void {
  clientOpts.subProtocol = 'Linux'
  clientOpts.signServerUrl = ''
  clientOpts.signServerToken = ''
  clientOpts.deviceName = 'XBot-Linux'
  clientOpts.useIpv6 = false
  clientOpts.autoConnect = true

  const qqProto = appStore.protocols.find((p) => p.id === 'qq')
  if (qqProto) {
    const subField = qqProto.fields.find((f) => f.key === 'subProtocol')
    const signField = qqProto.fields.find((f) => f.key === 'signServerUrl')
    const signTokenField = qqProto.fields.find((f) => f.key === 'signServerToken')
    const devField = qqProto.fields.find((f) => f.key === 'deviceName')
    if (
      subField?.defaultValue === 'Linux' ||
      subField?.defaultValue === 'MacOs' ||
      subField?.defaultValue === 'Windows'
    ) {
      clientOpts.subProtocol = subField.defaultValue
    }
    clientOpts.signServerUrl = signField?.defaultValue || ''
    clientOpts.signServerToken = signTokenField?.defaultValue || ''
    if (devField?.defaultValue) {
      clientOpts.deviceName = devField.defaultValue
    }
  }
  showSignToken.value = false

  if (typeof props.presetAutoConnect === 'boolean') {
    clientOpts.autoConnect = props.presetAutoConnect
  }

  const saved = props.presetSettings
  if (saved) {
    if (
      saved.subProtocol === 'Linux' ||
      saved.subProtocol === 'MacOs' ||
      saved.subProtocol === 'Windows'
    ) {
      clientOpts.subProtocol = saved.subProtocol
    }
    if (typeof saved.signServerUrl === 'string') {
      clientOpts.signServerUrl = saved.signServerUrl
    }
    if (typeof saved.deviceName === 'string' && saved.deviceName.trim()) {
      clientOpts.deviceName = saved.deviceName
    }
    if (typeof saved.useIpv6 === 'boolean') {
      clientOpts.useIpv6 = saved.useIpv6
    }
  }

  if (
    props.presetBotId &&
    Number.isFinite(props.presetBotId) &&
    props.presetBotId > 0
  ) {
    const idStr = String(props.presetBotId)
    clientOpts.botIdInput = idStr
    pwdForm.uinInput = idStr
  } else {
    clientOpts.botIdInput = ''
    pwdForm.uinInput = ''
  }

  clientOpts.nickname = props.presetNickname || ''
}

function selectSubProtocol(next: QqSubProtocol): void {
  const prevDefault = `XBot-${clientOpts.subProtocol}`
  if (!clientOpts.deviceName.trim() || clientOpts.deviceName === prevDefault) {
    clientOpts.deviceName = `XBot-${next}`
  }
  clientOpts.subProtocol = next
}

function switchMode(next: QqLoginMode): void {
  if (activeMode.value === next) return
  stopAllPolling()
  activeMode.value = next
}

function handleClose(): void {
  stopAllPolling()
  pwdForm.password = ''
  clientOpts.signServerToken = ''
  showSignToken.value = false
  emit('close')
}

function parseOptionalBotId(raw: string): number | undefined | null {
  const trimmed = raw.trim()
  if (!trimmed) return undefined
  const num = Number.parseInt(trimmed, 10)
  if (!Number.isFinite(num) || num <= 0 || String(num) !== trimmed) {
    return null
  }
  return num
}

async function pollQrSession(sessionId: string, epoch: number): Promise<void> {
  if (qrPollInFlight || epoch !== pollEpoch || qrSessionId.value !== sessionId) {
    return
  }
  qrPollInFlight = true
  try {
    const res = await apiFetch<QqQrPollResponse>(
      `/api/accounts/qq/qrcode/${encodeURIComponent(sessionId)}`,
    )
    if (epoch !== pollEpoch || qrSessionId.value !== sessionId) return

    if (res.uin !== undefined) qrUin.value = res.uin
    if (res.nickname !== undefined) qrNickname.value = res.nickname
    if (res.message !== undefined) qrMessage.value = res.message

    if (!res.success && res.state !== 'waitingForScan' && res.state !== 'waitingForConfirm') {
      stopAllPolling()
      qrState.value = 'error'
      qrMessage.value = res.message || '二维码状态查询失败'
      return
    }

    qrState.value = res.state

    if (res.state === 'confirmed') {
      stopAllPolling()
      await refreshAccountsAndConnections()
      const displayUin =
        res.uin ?? res.account?.botId ?? clientOpts.botIdInput.trim() ?? ''
      pushToast(`QQ #${displayUin} 已上线`, 'success')
      emit('completed')
      return
    }

    if (
      res.state === 'expired' ||
      res.state === 'canceled' ||
      res.state === 'error'
    ) {
      stopAllPolling()
    }
  } catch (e) {
    if (epoch !== pollEpoch) return
    stopAllPolling()
    qrState.value = 'error'
    qrMessage.value = e instanceof Error ? e.message : '轮询扫码状态失败'
  } finally {
    if (epoch === pollEpoch) {
      qrPollInFlight = false
    }
  }
}

async function startQrLogin(): Promise<void> {
  const parsedBotId = parseOptionalBotId(clientOpts.botIdInput)
  if (parsedBotId === null) {
    pushToast('实例 ID 必须为正整数（留空自动采用扫码 QQ 号）', 'error')
    return
  }

  stopAllPolling()
  qrLoading.value = true
  qrMessage.value = ''

  try {
    const payload: QqQrStartRequest = {
      botId: parsedBotId,
      nickname: clientOpts.nickname.trim() || undefined,
      subProtocol: clientOpts.subProtocol,
      signServerUrl: clientOpts.signServerUrl.trim(),
      signServerToken: clientOpts.signServerToken.trim() || undefined,
      deviceName: clientOpts.deviceName.trim() || 'XBot-Linux',
      useIpv6: clientOpts.useIpv6,
      autoConnect: clientOpts.autoConnect,
    }
    const res = await apiFetch<QqQrStartResponse>('/api/accounts/qq/qrcode/start', {
      method: 'POST',
      body: JSON.stringify(payload),
    })

    if (!res.success || !res.sessionId || !res.qrSvg) {
      qrState.value = 'error'
      qrMessage.value = res.message || '获取二维码失败'
      if (isSignServerError(qrMessage.value)) {
        showAdvanced.value = true
      }
      pushToast(qrMessage.value, 'error')
      return
    }

    qrSessionId.value = res.sessionId
    qrSvg.value = res.qrSvg
    qrExpiresIn.value = res.expiresIn || 120
    qrUin.value = undefined
    qrNickname.value = undefined
    qrMessage.value = res.message || ''
    qrState.value = 'waitingForScan'

    const currentEpoch = pollEpoch
    qrPollTimer = window.setInterval(() => {
      void pollQrSession(res.sessionId, currentEpoch)
    }, 2000)
  } catch (e) {
    qrState.value = 'error'
    qrMessage.value = e instanceof Error ? e.message : '请求登录二维码失败'
    if (isSignServerError(qrMessage.value)) {
      showAdvanced.value = true
    }
    pushToast(qrMessage.value, 'error')
  } finally {
    qrLoading.value = false
  }
}

async function pollPasswordNewDevice(
  sessionId: string,
  fallbackUin: number,
  epoch: number,
): Promise<void> {
  if (
    pwdPollInFlight ||
    epoch !== pollEpoch ||
    pwdSessionId.value !== sessionId
  ) {
    return
  }
  pwdPollInFlight = true
  try {
    const res = await apiFetch<QqPasswordStepResponse>(
      `/api/accounts/qq/password/${encodeURIComponent(sessionId)}/poll`,
    )
    if (epoch !== pollEpoch || pwdSessionId.value !== sessionId) return

    if (res.message) {
      pwdMessage.value = res.message
    }

    if (res.state === 'online') {
      stopAllPolling()
      pwdForm.password = ''
      await refreshAccountsAndConnections()
      const resolvedId = res.account?.botId || String(fallbackUin)
      pushToast(`QQ #${resolvedId} 已上线`, 'success')
      emit('completed')
      return
    }

    if (res.state === 'waitingForConfirm') {
      pwdStep.value = 'waitingForConfirm'
      return
    }

    if (res.state === 'expired' || res.state === 'failed' || !res.success) {
      stopAllPolling()
      pwdStep.value = res.state === 'expired' ? 'expired' : 'failed'
      pwdMessage.value =
        res.message ||
        (res.state === 'expired'
          ? '新设备验证二维码已过期，请重试'
          : '新设备安全验证未通过')
      pushToast(pwdMessage.value, 'error')
    }
  } catch (e) {
    if (epoch !== pollEpoch) return
    stopAllPolling()
    pwdStep.value = 'failed'
    pwdMessage.value = e instanceof Error ? e.message : '轮询新设备验证状态失败'
  } finally {
    if (epoch === pollEpoch) {
      pwdPollInFlight = false
    }
  }
}

async function applyPasswordStepResponse(
  res: QqPasswordStepResponse,
  fallbackUin: number,
): Promise<void> {
  if (res.state === 'online' && res.success) {
    stopAllPolling()
    pwdForm.password = ''
    captchaForm.ticket = ''
    captchaForm.randStr = ''
    await refreshAccountsAndConnections()
    const resolvedId = res.account?.botId || String(fallbackUin)
    pushToast(`QQ #${resolvedId} 已上线`, 'success')
    emit('completed')
    return
  }

  if (res.state === 'needCaptcha') {
    stopAllPolling()
    if (res.sessionId) pwdSessionId.value = res.sessionId
    pwdStep.value = 'needCaptcha'
    captchaUrl.value = res.captchaUrl || ''
    captchaForm.ticket = ''
    captchaForm.randStr = ''
    pwdMessage.value = res.message || '请在新标签页完成滑块验证后粘贴 ticket 与 randStr'
    return
  }

  if (res.state === 'needNewDeviceQr') {
    stopAllPolling()
    const sid = res.sessionId || pwdSessionId.value
    pwdSessionId.value = sid
    pwdStep.value = 'needNewDeviceQr'
    newDeviceQrSvg.value = res.qrSvg || ''
    newDeviceVerifyUrl.value = res.verifyUrl || ''
    pwdMessage.value = res.message || '请使用手机 QQ 扫描下方二维码完成新设备验证'

    if (sid) {
      const currentEpoch = pollEpoch
      pwdPollTimer = window.setInterval(() => {
        void pollPasswordNewDevice(sid, fallbackUin, currentEpoch)
      }, 2000)
    }
    return
  }

  stopAllPolling()
  pwdStep.value = res.state === 'expired' ? 'expired' : 'failed'
  pwdMessage.value = res.message || '密码登录未通过，请检查凭据或改用扫码登录'
  if (isSignServerError(pwdMessage.value)) {
    showAdvanced.value = true
  }
  pushToast(pwdMessage.value, 'error')
}

async function submitPasswordStart(): Promise<void> {
  const parsedUin = parseOptionalBotId(pwdForm.uinInput)
  if (!parsedUin) {
    pushToast('请输入有效的正整数 QQ 号', 'error')
    return
  }
  if (!pwdForm.password) {
    pushToast('请输入 QQ 登录密码', 'error')
    return
  }

  stopAllPolling()
  pwdSubmitting.value = true
  pwdMessage.value = ''

  try {
    const payload: QqPasswordStartRequest = {
      uin: parsedUin,
      password: pwdForm.password,
      nickname: clientOpts.nickname.trim() || undefined,
      subProtocol: clientOpts.subProtocol,
      signServerUrl: clientOpts.signServerUrl.trim(),
      signServerToken: clientOpts.signServerToken.trim() || undefined,
      deviceName: clientOpts.deviceName.trim() || 'XBot-Linux',
      useIpv6: clientOpts.useIpv6,
      autoConnect: clientOpts.autoConnect,
    }
    const res = await apiFetch<QqPasswordStepResponse>(
      '/api/accounts/qq/password/start',
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    )
    await applyPasswordStepResponse(res, parsedUin)
  } catch (e) {
    pwdStep.value = 'failed'
    pwdMessage.value = e instanceof Error ? e.message : '发起密码登录失败'
    if (isSignServerError(pwdMessage.value)) {
      showAdvanced.value = true
    }
    pushToast(pwdMessage.value, 'error')
  } finally {
    pwdSubmitting.value = false
  }
}

async function submitCaptchaTicket(): Promise<void> {
  if (!pwdSessionId.value) {
    pushToast('登录会话已失效，请重新发起', 'error')
    pwdStep.value = 'idle'
    return
  }
  const ticket = captchaForm.ticket.trim()
  const randStr = captchaForm.randStr.trim()
  if (!ticket || !randStr) {
    pushToast('请填写 ticket 与 randStr', 'error')
    return
  }

  const parsedUin = parseOptionalBotId(pwdForm.uinInput) || 0
  submittingCaptcha.value = true
  try {
    const payload: QqPasswordCaptchaRequest = { ticket, randStr }
    const res = await apiFetch<QqPasswordStepResponse>(
      `/api/accounts/qq/password/${encodeURIComponent(pwdSessionId.value)}/captcha`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    )
    await applyPasswordStepResponse(res, parsedUin)
  } catch (e) {
    pwdMessage.value = e instanceof Error ? e.message : '提交验证票据失败'
    pushToast(pwdMessage.value, 'error')
  } finally {
    submittingCaptcha.value = false
  }
}

function resetPasswordFlow(): void {
  stopAllPolling()
  pwdStep.value = 'idle'
  pwdSessionId.value = ''
  pwdMessage.value = ''
  captchaUrl.value = ''
  captchaForm.ticket = ''
  captchaForm.randStr = ''
  newDeviceQrSvg.value = ''
  newDeviceVerifyUrl.value = ''
}

async function submitCreateOffline(): Promise<void> {
  const parsedBotId = parseOptionalBotId(clientOpts.botIdInput)
  if (parsedBotId === null) {
    pushToast('实例 ID 必须为正整数（留空自动分配）', 'error')
    return
  }

  creatingOffline.value = true
  try {
    await apiFetch('/api/accounts', {
      method: 'POST',
      body: JSON.stringify({
        protocol: 'qq',
        botId: parsedBotId,
        nickname: clientOpts.nickname.trim() || undefined,
        autoConnect: false,
        settings: {
          subProtocol: clientOpts.subProtocol,
          signServerUrl: clientOpts.signServerUrl.trim(),
          signServerToken: clientOpts.signServerToken.trim() || undefined,
          deviceName: clientOpts.deviceName.trim() || 'XBot-Linux',
          useIpv6: clientOpts.useIpv6,
        },
      }),
    })
    await refreshAccountsAndConnections()
    pushToast('已创建离线 QQ 实例', 'success')
    emit('completed')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '创建离线实例失败', 'error')
  } finally {
    creatingOffline.value = false
  }
}

watch(
  () => props.open,
  (isOpen) => {
    if (!isOpen) {
      stopAllPolling()
    } else {
      syncProtocolDefaults()
    }
  },
)

watch(
  () => [
    props.presetBotId,
    props.presetNickname,
    props.presetAutoConnect,
    props.presetSettings,
  ],
  () => {
    syncProtocolDefaults()
  },
)

onMounted(() => {
  syncProtocolDefaults()
})

onUnmounted(() => {
  stopAllPolling()
})
</script>

<template>
  <div
    :class="embedded ? '' : 'md-scrim'"
    @click="!embedded && handleClose()"
  >
    <div
      v-if="open"
      :class="embedded ? 'space-y-4' : 'md-dialog md-dialog-lg space-y-4'"
      @click.stop
    >
      <!-- Standalone Dialog Header -->
      <div v-if="!embedded" class="flex items-start justify-between gap-3">
        <div>
          <h3 class="md-title-lg">
            {{ presetBotId ? `重新登录 QQ #${presetBotId}` : '接入 QQ 实例' }}
          </h3>
          <p v-if="presetNickname" class="md-caption mt-0.5">{{ presetNickname }}</p>
        </div>

        <button
          type="button"
          class="md-icon-btn md-icon-btn-sm"
          title="关闭"
          @click="handleClose"
        >
          <X class="w-4 h-4" />
        </button>
      </div>

      <!-- MD3 Primary Tabs -->
      <div class="md-tabs" role="tablist">
        <button
          type="button"
          role="tab"
          class="md-tab"
          :class="activeMode === 'qrcode' ? 'md-tab-active' : ''"
          @click="switchMode('qrcode')"
        >
          扫码登录
        </button>
        <button
          type="button"
          role="tab"
          class="md-tab"
          :class="activeMode === 'password' ? 'md-tab-active' : ''"
          @click="switchMode('password')"
        >
          密码登录
        </button>
        <button
          v-if="!presetBotId"
          type="button"
          role="tab"
          class="md-tab"
          :class="activeMode === 'offline' ? 'md-tab-active' : ''"
          @click="switchMode('offline')"
        >
          离线预建
        </button>
      </div>

      <!-- Wizard Error Banner -->
      <div
        v-if="activeWizardError"
        role="alert"
        class="rounded-2xl bg-md-error-container text-md-on-error-container p-3.5 flex items-start justify-between gap-3 md-body"
      >
        <div class="flex items-start gap-2 min-w-0">
          <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
          <div class="space-y-0.5 min-w-0">
            <div v-if="activeWizardError.isSign" class="font-medium">签名服务连接异常</div>
            <p class="text-xs break-words leading-relaxed">{{ activeWizardError.message }}</p>
          </div>
        </div>

        <button
          type="button"
          class="md-btn-tonal md-btn-sm shrink-0"
          @click="openSignSettings"
        >
          配置签名
        </button>
      </div>

      <!-- ==================== MODE 1: QR CODE ==================== -->
      <div v-if="activeMode === 'qrcode'" class="md-pane p-5 flex flex-col items-center text-center space-y-4">
        <span class="md-badge" :class="qrStatusBadge.cls">
          <Loader2
            v-if="qrState === 'waitingForScan' || qrState === 'waitingForConfirm'"
            class="w-3 h-3 animate-spin"
          />
          <CheckCircle2 v-else-if="qrState === 'confirmed'" class="w-3 h-3" />
          <AlertCircle v-else-if="qrTerminal" class="w-3 h-3" />
          <span>{{ qrStatusBadge.text }}</span>
        </span>

        <div
          class="relative w-48 h-48 rounded-2xl bg-white p-3 shadow-[var(--md-elevation-1)] flex items-center justify-center overflow-hidden"
        >
          <img
            v-if="qrDataUri"
            :src="qrDataUri"
            alt="QQ 登录二维码"
            class="w-full h-full object-contain select-none"
            :class="qrTerminal ? 'opacity-20 blur-[1px]' : ''"
          />

          <div
            v-else
            class="flex flex-col items-center justify-center gap-2 text-neutral-500 px-3"
          >
            <QrCode class="w-11 h-11 opacity-40" />
            <span class="text-xs">手机 QQ 扫码授权 ({{ clientOpts.subProtocol }})</span>
          </div>

          <button
            v-if="qrDataUri && qrTerminal"
            type="button"
            class="absolute inset-0 bg-black/60 text-white flex flex-col items-center justify-center gap-1.5 p-3 cursor-pointer"
            :disabled="qrLoading"
            @click="startQrLogin"
          >
            <RefreshCw class="w-6 h-6" :class="qrLoading ? 'animate-spin' : ''" />
            <span class="text-xs font-medium">点击刷新</span>
          </button>
        </div>

        <p class="md-caption">
          使用手机 QQ 扫描二维码并确认（有效期 {{ qrExpiresIn }} 秒）
        </p>

        <div class="flex items-center justify-center gap-2">
          <button
            type="button"
            class="md-btn-filled"
            :disabled="qrLoading"
            @click="startQrLogin"
          >
            <RefreshCw v-if="qrDataUri" class="w-4 h-4" :class="qrLoading ? 'animate-spin' : ''" />
            <QrCode v-else class="w-4 h-4" />
            <span>
              {{ qrLoading ? '请求中...' : qrDataUri ? '刷新二维码' : '获取二维码' }}
            </span>
          </button>
          <button type="button" class="md-btn-text" @click="handleClose">关闭</button>
        </div>
      </div>

      <!-- ==================== MODE 2: PASSWORD ==================== -->
      <div v-else-if="activeMode === 'password'" class="space-y-4">
        <form
          v-if="pwdStep === 'idle' || pwdStep === 'failed' || pwdStep === 'expired'"
          class="space-y-4"
          @submit.prevent="submitPasswordStart"
        >
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div class="space-y-1">
              <label class="md-label text-md-on-surface-variant block">QQ 号</label>
              <input
                v-model="pwdForm.uinInput"
                type="text"
                inputmode="numeric"
                autocomplete="username"
                placeholder="123456789"
                class="md-field font-mono"
              />
            </div>

            <div class="space-y-1">
              <label class="md-label text-md-on-surface-variant block">密码</label>
              <div class="relative">
                <input
                  v-model="pwdForm.password"
                  :type="showPassword ? 'text' : 'password'"
                  autocomplete="current-password"
                  placeholder="仅换取令牌，不明文存储"
                  class="md-field pr-10"
                />
                <button
                  type="button"
                  class="md-icon-btn md-icon-btn-sm absolute right-1.5 top-1/2 -translate-y-1/2"
                  @click="showPassword = !showPassword"
                >
                  <EyeOff v-if="showPassword" class="w-4 h-4" />
                  <Eye v-else class="w-4 h-4" />
                </button>
              </div>
            </div>
          </div>

          <div class="flex items-center justify-end gap-2">
            <button type="button" class="md-btn-text" @click="handleClose">取消</button>
            <button type="submit" class="md-btn-filled" :disabled="pwdSubmitting">
              <Loader2 v-if="pwdSubmitting" class="w-4 h-4 animate-spin" />
              <span>{{ pwdSubmitting ? '验证中...' : '登录' }}</span>
            </button>
          </div>
        </form>

        <!-- Slider Captcha Step -->
        <form
          v-else-if="pwdStep === 'needCaptcha'"
          class="md-pane p-4 space-y-3.5"
          @submit.prevent="submitCaptchaTicket"
        >
          <div class="flex items-start gap-2.5">
            <ShieldAlert class="w-4.5 h-4.5 text-md-primary shrink-0 mt-0.5" />
            <div class="space-y-0.5">
              <div class="md-title">安全滑块验证</div>
              <p class="md-caption">{{ pwdMessage }}</p>
            </div>
          </div>

          <div>
            <a
              v-if="safeCaptchaUrl"
              :href="safeCaptchaUrl"
              target="_blank"
              rel="noopener noreferrer"
              class="md-btn-tonal md-btn-sm"
            >
              <ExternalLink class="w-3.5 h-3.5" />
              <span>打开滑块验证页</span>
            </a>
            <span v-else class="md-caption text-md-error">未获取到有效验证链接，请返回重试</span>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <input
              v-model="captchaForm.ticket"
              type="text"
              placeholder="ticket"
              class="md-field md-field-sm font-mono"
            />
            <input
              v-model="captchaForm.randStr"
              type="text"
              placeholder="randStr (如 @xxx)"
              class="md-field md-field-sm font-mono"
            />
          </div>

          <div class="flex items-center justify-between gap-2">
            <button
              type="button"
              class="md-btn-text md-btn-sm"
              :disabled="submittingCaptcha"
              @click="resetPasswordFlow"
            >
              返回
            </button>
            <button type="submit" class="md-btn-filled md-btn-sm" :disabled="submittingCaptcha">
              {{ submittingCaptcha ? '提交中...' : '提交票据' }}
            </button>
          </div>
        </form>

        <!-- New Device QR Step -->
        <div
          v-else-if="pwdStep === 'needNewDeviceQr' || pwdStep === 'waitingForConfirm'"
          class="md-pane p-5 flex flex-col items-center text-center space-y-3.5"
        >
          <span class="md-badge md-badge-tonal">
            <Loader2 class="w-3 h-3 animate-spin" />
            <span>等待手机扫码确认新设备</span>
          </span>

          <div
            v-if="newDeviceQrDataUri"
            class="w-44 h-44 rounded-2xl bg-white p-3 shadow-[var(--md-elevation-1)]"
          >
            <img
              :src="newDeviceQrDataUri"
              alt="设备验证二维码"
              class="w-full h-full object-contain"
            />
          </div>

          <p class="md-caption max-w-sm">{{ pwdMessage }}</p>

          <div class="flex items-center gap-2">
            <a
              v-if="safeVerifyUrl"
              :href="safeVerifyUrl"
              target="_blank"
              rel="noopener noreferrer"
              class="md-btn-outlined md-btn-sm"
            >
              <ExternalLink class="w-3.5 h-3.5" />
              <span>打开验证链接</span>
            </a>
            <button type="button" class="md-btn-text md-btn-sm" @click="resetPasswordFlow">
              返回
            </button>
          </div>
        </div>
      </div>

      <!-- ==================== MODE 3: OFFLINE PRE-CREATE ==================== -->
      <form
        v-else
        class="space-y-4"
        @submit.prevent="submitCreateOffline"
      >
        <p class="md-caption">
          预先注册离线 QQ 实例，便于提前配置网关端口或复用已有 <code class="font-mono">keystore.json</code> 上线。
        </p>

        <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <div class="space-y-1">
            <label class="md-label text-md-on-surface-variant block">QQ 号（可选）</label>
            <input
              v-model="clientOpts.botIdInput"
              type="text"
              inputmode="numeric"
              placeholder="留空自动分配"
              class="md-field font-mono"
            />
          </div>
          <div class="space-y-1">
            <label class="md-label text-md-on-surface-variant block">备注昵称（可选）</label>
            <input
              v-model="clientOpts.nickname"
              type="text"
              placeholder="例如 QQ-主号"
              class="md-field"
            />
          </div>
        </div>

        <div class="flex items-center justify-end gap-2">
          <button type="button" class="md-btn-text" @click="handleClose">取消</button>
          <button type="submit" class="md-btn-filled" :disabled="creatingOffline">
            {{ creatingOffline ? '创建中...' : '创建离线实例' }}
          </button>
        </div>
      </form>

      <!-- Single Shared Collapsible Advanced Options (Zero Duplication) -->
      <div class="md-list">
        <button
          type="button"
          class="w-full px-4 py-2.5 flex items-center justify-between gap-2 text-left cursor-pointer hover:bg-md-on-surface/4 transition-colors"
          @click="showAdvanced = !showAdvanced"
        >
          <div class="flex flex-wrap items-center gap-1.5 min-w-0">
            <span class="md-label">协议与签名选项</span>
            <span class="md-badge md-badge-neutral font-mono">
              {{ clientOpts.subProtocol }}
            </span>
            <span
              class="md-badge"
              :class="clientOpts.signServerUrl.trim() ? 'md-badge-tonal' : 'md-badge-neutral'"
            >
              {{ clientOpts.signServerUrl.trim() ? '自定义签名' : '本地签名' }}
            </span>
            <span
              v-if="clientOpts.signServerToken.trim() || hasSavedSignToken"
              class="md-badge md-badge-tonal"
            >
              Token
            </span>
          </div>
          <ChevronUp v-if="showAdvanced" class="w-4 h-4 text-md-on-surface-variant shrink-0" />
          <ChevronDown v-else class="w-4 h-4 text-md-on-surface-variant shrink-0" />
        </button>

        <div v-if="showAdvanced" class="p-4 space-y-3">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <span class="md-label text-md-on-surface-variant">协议端</span>
            <div class="md-segmented">
              <button
                v-for="sp in SUB_PROTOCOLS"
                :key="sp.id"
                type="button"
                class="md-segmented-item"
                :class="clientOpts.subProtocol === sp.id ? 'md-segmented-active' : ''"
                @click="selectSubProtocol(sp.id)"
              >
                {{ sp.label }}
              </button>
            </div>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
            <div class="space-y-1">
              <label class="md-caption block">设备名称</label>
              <input
                v-model="clientOpts.deviceName"
                type="text"
                placeholder="XBot-Linux"
                class="md-field md-field-sm font-mono"
              />
            </div>

            <div v-if="activeMode !== 'offline'" class="space-y-1">
              <label class="md-caption block">显示昵称（可选）</label>
              <input
                v-model="clientOpts.nickname"
                type="text"
                placeholder="默认采用 QQ 昵称"
                class="md-field md-field-sm"
              />
            </div>

            <div v-if="activeMode === 'qrcode' && !presetBotId" class="space-y-1 sm:col-span-2">
              <label class="md-caption block">指定实例 ID（可选，默认采用扫码 QQ 号）</label>
              <input
                v-model="clientOpts.botIdInput"
                type="text"
                inputmode="numeric"
                placeholder="留空自动采用扫码 UIN"
                class="md-field md-field-sm font-mono"
              />
            </div>

            <div class="space-y-1">
              <label class="md-caption block">签名服务 URL（可选）</label>
              <input
                ref="signServerUrlInput"
                v-model="clientOpts.signServerUrl"
                type="text"
                :placeholder="DEFAULT_LOCAL_SIGN_URL"
                class="md-field md-field-sm font-mono"
              />
            </div>

            <div class="space-y-1">
              <label class="md-caption block">签名 Token（可选）</label>
              <div class="relative">
                <input
                  v-model="clientOpts.signServerToken"
                  :type="showSignToken ? 'text' : 'password'"
                  autocomplete="off"
                  :placeholder="hasSavedSignToken ? '已保存，留空不变' : 'Bearer Token'"
                  class="md-field md-field-sm font-mono pr-8"
                />
                <button
                  type="button"
                  class="md-icon-btn md-icon-btn-sm absolute right-1 top-1/2 -translate-y-1/2"
                  @click="showSignToken = !showSignToken"
                >
                  <EyeOff v-if="showSignToken" class="w-3.5 h-3.5" />
                  <Eye v-else class="w-3.5 h-3.5" />
                </button>
              </div>
            </div>
          </div>

          <div class="flex flex-wrap items-center gap-5 pt-1">
            <label class="inline-flex items-center gap-2 cursor-pointer">
              <input v-model="clientOpts.useIpv6" type="checkbox" class="md-switch" />
              <span class="md-label">优先 IPv6</span>
            </label>

            <label v-if="activeMode !== 'offline'" class="inline-flex items-center gap-2 cursor-pointer">
              <input v-model="clientOpts.autoConnect" type="checkbox" class="md-switch" />
              <span class="md-label">启动时自动重连</span>
            </label>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
