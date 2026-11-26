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
  KeyRound,
  Loader2,
  QrCode,
  RefreshCw,
  Settings2,
  ShieldAlert,
  Smartphone,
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
  }>(),
  {
    open: true,
    embedded: false,
    presetBotId: null,
    presetNickname: '',
  },
)

const emit = defineEmits<{
  (e: 'close'): void
  (e: 'completed'): void
}>()

type QqLoginMode = 'qrcode' | 'password' | 'offline'

const DEFAULT_LOCAL_SIGN_URL = 'http://127.0.0.1:13006/api/sign'

const SUB_PROTOCOLS: Array<{ id: QqSubProtocol; label: string }> = [
  { id: 'Linux', label: 'Linux (默认)' },
  { id: 'MacOs', label: 'MacOs' },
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

// Deterministic timer & in-flight request guards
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
      return {
        text: '等待手机 QQ 扫码...',
        tone: 'bg-md-primary-container text-md-on-primary-container',
      }
    case 'waitingForConfirm':
      return {
        text: `已扫码 (QQ: ${qrUin.value ?? '未知'}${qrNickname.value ? ` · ${qrNickname.value}` : ''})，请在手机确认`,
        tone: 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300',
      }
    case 'confirmed':
      return {
        text: `登录成功 (QQ: ${qrUin.value ?? ''})`,
        tone: 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300',
      }
    case 'expired':
      return {
        text: '二维码已过期，点击刷新',
        tone: 'bg-amber-500/20 text-amber-800 dark:text-amber-200',
      }
    case 'canceled':
      return {
        text: '已取消扫码授权，点击刷新',
        tone: 'bg-md-surface-container-highest text-md-on-surface-variant',
      }
    case 'error':
      return {
        text: isSignServerError(qrMessage.value)
          ? '签名服务异常，请检查上方配置后重试'
          : '获取或刷新二维码失败，点击重试',
        tone: 'bg-md-error-container text-md-on-error-container',
      }
    default:
      return {
        text: '点击下方按钮获取实时登录二维码',
        tone: 'bg-md-surface-container-highest text-md-on-surface-variant',
      }
  }
})

function syncProtocolDefaults(): void {
  const qqProto = appStore.protocols.find((p) => p.id === 'qq')
  if (qqProto) {
    const subField = qqProto.fields.find((f) => f.key === 'subProtocol')
    const signField = qqProto.fields.find((f) => f.key === 'signServerUrl')
    const signTokenField = qqProto.fields.find(
      (f) => f.key === 'signServerToken',
    )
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
      pushToast(`QQ 实例 #${displayUin} 已扫码上线`, 'success')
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
    pushToast('指定实例 ID 必须为正整数（留空则按扫码 QQ 号自动分配）', 'error')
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
      signServerUrl: clientOpts.signServerUrl.trim() || undefined,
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
      pushToast(`QQ 实例 #${resolvedId} 已完成设备验证上线`, 'success')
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
          ? '新设备验证二维码已过期，请重新发起密码登录'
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
    pushToast(`QQ 实例 #${resolvedId} 已登录上线`, 'success')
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
    pwdMessage.value =
      res.message || '本次登录需要完成安全滑块验证，请在新标签页完成后粘贴票据'
    return
  }

  if (res.state === 'needNewDeviceQr') {
    stopAllPolling()
    const sid = res.sessionId || pwdSessionId.value
    pwdSessionId.value = sid
    pwdStep.value = 'needNewDeviceQr'
    newDeviceQrSvg.value = res.qrSvg || ''
    newDeviceVerifyUrl.value = res.verifyUrl || ''
    pwdMessage.value =
      res.message || '检测到非常用设备登录，请使用手机 QQ 扫描下方二维码完成设备验证'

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
  pwdMessage.value = res.message || '账号密码登录未通过，请检查凭据或改用手机扫码登录'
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
      signServerUrl: clientOpts.signServerUrl.trim() || undefined,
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
    pwdMessage.value = e instanceof Error ? e.message : '发起密码登录请求失败'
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
    pushToast('登录会话已失效，请重新发起密码登录', 'error')
    pwdStep.value = 'idle'
    return
  }
  const ticket = captchaForm.ticket.trim()
  const randStr = captchaForm.randStr.trim()
  if (!ticket || !randStr) {
    pushToast('请完整填写滑块验证返回的 ticket 与 randStr', 'error')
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
    pwdMessage.value = e instanceof Error ? e.message : '提交滑块验证票据失败'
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
    pushToast('机器人实例 ID（QQ 号）必须为正整数，留空则自动生成', 'error')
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
    pushToast('已预建离线 QQ 机器人实例，可随时配置网关或扫码上线', 'success')
    emit('completed')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '预建离线 QQ 实例失败', 'error')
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
  () => [props.presetBotId, props.presetNickname],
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
    :class="embedded ? '' : 'md-dialog-scrim'"
    @click="!embedded && handleClose()"
  >
    <div
      v-if="open"
      :class="
        embedded
          ? 'space-y-4'
          : 'md-dialog !max-w-2xl max-h-[92dvh] overflow-y-auto space-y-5'
      "
      @click.stop
    >
      <!-- Standalone Dialog Header -->
      <div v-if="!embedded" class="flex items-start justify-between gap-3">
        <div class="space-y-1">
          <div class="flex flex-wrap items-center gap-2">
            <h3 class="md-headline-small">QQ (NTQQ Linux/PC) 登录向导</h3>
            <span
              class="px-2.5 py-0.5 rounded-full bg-md-primary-container text-md-on-primary-container md-label-small font-mono"
            >
              Linux / PC
            </span>
          </div>
          <p class="md-body-small text-md-on-surface-variant">
            <template v-if="presetBotId">
              正在为实例
              <strong class="text-md-on-surface font-mono">#{{ presetBotId }}</strong>
              <span v-if="presetNickname">（{{ presetNickname }}）</span>
              执行扫码或密码重连验证，原有 OneBot 网关配置与消息记录将完整保留。
            </template>
            <template v-else>
              支持手机扫码授权、PC 账号密码验证及预建离线会话，自动持久化 Keystore 供后续免扫码快速重连。
            </template>
          </p>
        </div>

        <button
          type="button"
          class="md-icon-btn !w-9 !h-9 shrink-0"
          title="关闭向导"
          @click="handleClose"
        >
          <X class="w-4.5 h-4.5" />
        </button>
      </div>

      <!-- Embedded Wizard Banner -->
      <div
        v-else
        class="rounded-2xl bg-md-primary-container/50 text-md-on-primary-container px-4 py-3 flex flex-wrap items-center justify-between gap-2"
      >
        <div class="flex items-center gap-2">
          <Smartphone class="w-4 h-4 text-md-primary shrink-0" />
          <span class="md-title-small">QQ (NTQQ Linux/PC) 登录向导</span>
        </div>
        <span class="md-label-small opacity-85">
          登录成功后自动挂载独立 OneBot v11 网关与 Keystore
        </span>
      </div>

      <!-- 3 Login Modes Segmented Selector -->
      <div
        class="grid grid-cols-1 sm:grid-cols-3 rounded-2xl sm:rounded-full border border-md-outline overflow-hidden bg-md-surface-container-lowest"
        role="tablist"
      >
        <button
          type="button"
          role="tab"
          :aria-selected="activeMode === 'qrcode'"
          class="flex items-center justify-center gap-1.5 h-10 px-3 text-xs sm:text-[13px] font-medium cursor-pointer transition border-b sm:border-b-0 sm:border-r border-md-outline/60"
          :class="
            activeMode === 'qrcode'
              ? 'bg-md-secondary-container text-md-on-secondary-container'
              : 'text-md-on-surface hover:bg-md-surface-container'
          "
          @click="switchMode('qrcode')"
        >
          <QrCode class="w-4 h-4 shrink-0" />
          <span>手机扫码登录（推荐）</span>
        </button>

        <button
          type="button"
          role="tab"
          :aria-selected="activeMode === 'password'"
          class="flex items-center justify-center gap-1.5 h-10 px-3 text-xs sm:text-[13px] font-medium cursor-pointer transition border-b sm:border-b-0 sm:border-r border-md-outline/60"
          :class="
            activeMode === 'password'
              ? 'bg-md-secondary-container text-md-on-secondary-container'
              : 'text-md-on-surface hover:bg-md-surface-container'
          "
          @click="switchMode('password')"
        >
          <KeyRound class="w-4 h-4 shrink-0" />
          <span>账号密码登录</span>
        </button>

        <button
          type="button"
          role="tab"
          :aria-selected="activeMode === 'offline'"
          class="flex items-center justify-center gap-1.5 h-10 px-3 text-xs sm:text-[13px] font-medium cursor-pointer transition"
          :class="
            activeMode === 'offline'
              ? 'bg-md-secondary-container text-md-on-secondary-container'
              : 'text-md-on-surface hover:bg-md-surface-container'
          "
          @click="switchMode('offline')"
        >
          <Settings2 class="w-4 h-4 shrink-0" />
          <span>仅预建离线实例（高级）</span>
        </button>
      </div>

      <!-- Collapsible Compact Client Options (Shared by Mode 1 & Mode 2) -->
      <div
        v-if="activeMode !== 'offline'"
        class="md-card-outlined overflow-hidden"
      >
        <button
          type="button"
          class="w-full px-4 py-3 flex items-center justify-between gap-2 text-left cursor-pointer hover:bg-md-surface-container-low transition"
          @click="showAdvanced = !showAdvanced"
        >
          <div class="flex flex-wrap items-center gap-2 min-w-0">
            <span class="md-label-large">客户端高级参数</span>
            <span
              class="px-2 py-0.5 rounded-md bg-md-surface-container font-mono md-label-small text-md-on-surface-variant"
            >
              {{ clientOpts.subProtocol }} · {{ clientOpts.deviceName || 'XBot-Linux' }}
            </span>
            <span
              class="px-2 py-0.5 rounded-md md-label-small"
              :class="
                clientOpts.signServerUrl.trim()
                  ? 'bg-md-primary-container text-md-on-primary-container'
                  : 'bg-md-surface-container text-md-on-surface-variant'
              "
            >
              {{ clientOpts.signServerUrl.trim() ? '自定义签名端' : '本地 ntqq-sign' }}
            </span>
            <span
              v-if="clientOpts.signServerToken.trim()"
              class="px-2 py-0.5 rounded-md bg-md-secondary-container text-md-on-secondary-container md-label-small"
            >
              Bearer 鉴权
            </span>
            <span
              v-if="clientOpts.useIpv6"
              class="px-2 py-0.5 rounded-md bg-md-secondary-container text-md-on-secondary-container md-label-small"
            >
              IPv6
            </span>
            <span
              v-if="clientOpts.autoConnect"
              class="px-2 py-0.5 rounded-md bg-md-surface-container text-md-on-surface-variant md-label-small"
            >
              自动重连
            </span>
          </div>
          <ChevronUp
            v-if="showAdvanced"
            class="w-4 h-4 text-md-on-surface-variant shrink-0"
          />
          <ChevronDown
            v-else
            class="w-4 h-4 text-md-on-surface-variant shrink-0"
          />
        </button>

        <div
          v-if="showAdvanced"
          class="px-4 pb-4 pt-2 border-t border-md-outline-variant/60 space-y-3.5"
        >
          <div class="space-y-1.5">
            <label class="md-label-medium text-md-on-surface-variant">
              NTQQ 协议端类型 (subProtocol)
            </label>
            <div class="md-segmented">
              <button
                v-for="sp in SUB_PROTOCOLS"
                :key="sp.id"
                type="button"
                class="md-segmented-item !h-8 !px-3.5 !text-xs"
                :class="
                  clientOpts.subProtocol === sp.id ? 'md-segmented-active' : ''
                "
                @click="selectSubProtocol(sp.id)"
              >
                {{ sp.label }}
              </button>
            </div>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">
                设备名称 (deviceName)
              </label>
              <input
                v-model="clientOpts.deviceName"
                type="text"
                placeholder="XBot-Linux"
                class="md-input font-mono !text-xs"
              />
            </div>

            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">
                显示昵称（可选）
              </label>
              <input
                v-model="clientOpts.nickname"
                type="text"
                placeholder="留空自动使用 QQ 账号昵称"
                class="md-input !text-xs"
              />
            </div>

            <div v-if="activeMode === 'qrcode'" class="space-y-1 sm:col-span-2">
              <label class="md-label-medium text-md-on-surface-variant">
                绑定实例 ID（可选，默认采用扫码 QQ 号）
              </label>
              <input
                v-model="clientOpts.botIdInput"
                type="text"
                inputmode="numeric"
                placeholder="留空自动采用扫码 UIN"
                class="md-input font-mono !text-xs"
              />
            </div>
          </div>

          <div class="space-y-1.5">
            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div class="space-y-1">
                <label class="md-label-medium text-md-on-surface-variant">
                  签名服务 URL（signServerUrl，可选）
                </label>
                <input
                  ref="signServerUrlInput"
                  v-model="clientOpts.signServerUrl"
                  type="text"
                  :placeholder="`留空默认使用本地容器 ${DEFAULT_LOCAL_SIGN_URL}`"
                  class="md-input font-mono !text-xs"
                />
              </div>

              <div class="space-y-1">
                <label class="md-label-medium text-md-on-surface-variant">
                  签名鉴权令牌（signServerToken，可选）
                </label>
                <div class="relative">
                  <input
                    v-model="clientOpts.signServerToken"
                    :type="showSignToken ? 'text' : 'password'"
                    autocomplete="off"
                    placeholder="留空无鉴权；支持 /sec-sign Bearer Token"
                    class="md-input font-mono !text-xs !pr-9"
                  />
                  <button
                    type="button"
                    class="md-icon-btn !w-7 !h-7 absolute right-1 top-1/2 -translate-y-1/2"
                    :title="showSignToken ? '隐藏签名令牌' : '显示签名令牌'"
                    @click="showSignToken = !showSignToken"
                  >
                    <EyeOff v-if="showSignToken" class="w-3.5 h-3.5" />
                    <Eye v-else class="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            </div>

            <p class="md-body-small text-md-on-surface-variant leading-relaxed">
              留空默认使用本地 <code class="font-mono">ntqq-sign</code> 容器（<code class="font-mono">{{ DEFAULT_LOCAL_SIGN_URL }}</code>）并自动通过 <code class="font-mono">/appinfo</code> 同步协议版本（避免手机 QQ 扫码提示「升级版本」）；对接外部 <code class="font-mono">HttpSigner</code>（<code class="font-mono">/sec-sign</code>）端点时可填写 <code class="font-mono">signServerToken</code> 启用 Bearer 鉴权。
            </p>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
            <label
              class="flex items-center justify-between gap-2.5 p-2.5 rounded-xl bg-md-surface-container"
            >
              <div>
                <div class="md-label-large !text-xs">启用 IPv6 接入点</div>
                <div class="md-body-small text-md-on-surface-variant">
                  优先连接 msfwifiv6 服务器
                </div>
              </div>
              <input v-model="clientOpts.useIpv6" type="checkbox" class="md-switch" />
            </label>

            <label
              class="flex items-center justify-between gap-2.5 p-2.5 rounded-xl bg-md-surface-container"
            >
              <div>
                <div class="md-label-large !text-xs">自动重连上线</div>
                <div class="md-body-small text-md-on-surface-variant">
                  网关重启后通过 Keystore 自动重连
                </div>
              </div>
              <input v-model="clientOpts.autoConnect" type="checkbox" class="md-switch" />
            </label>
          </div>
        </div>
      </div>

      <!-- Wizard Error Banner (SignServer / Login Start Diagnostics) -->
      <div
        v-if="activeWizardError"
        role="alert"
        class="rounded-2xl bg-md-error-container text-md-on-error-container p-3.5 flex flex-col sm:flex-row sm:items-start justify-between gap-3 md-body-small"
      >
        <div class="flex items-start gap-2.5 min-w-0">
          <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
          <div class="space-y-1 min-w-0">
            <div v-if="activeWizardError.isSign" class="font-semibold">
              签名服务（SignServer）调用失败
            </div>
            <p class="break-words leading-relaxed">
              {{ activeWizardError.message }}
            </p>
            <p
              v-if="activeWizardError.isSign"
              class="text-xs opacity-90 leading-relaxed"
            >
              请检查本地 <code class="font-mono">ntqq-sign</code> 容器（<code class="font-mono">{{ DEFAULT_LOCAL_SIGN_URL }}</code>）是否运行，或在上方「客户端高级参数」中调整 <code class="font-mono">signServerUrl</code> / <code class="font-mono">signServerToken</code> 后重试。
            </p>
          </div>
        </div>

        <button
          type="button"
          class="shrink-0 self-end sm:self-start px-3 py-1.5 rounded-xl bg-md-surface/85 text-md-on-surface hover:bg-md-surface md-label-small font-medium cursor-pointer transition"
          @click="openSignSettings"
        >
          {{ showAdvanced ? '定位签名参数' : '展开客户端高级参数' }}
        </button>
      </div>

      <!-- ==================== MODE 1: QR CODE LOGIN ==================== -->
      <div v-if="activeMode === 'qrcode'" class="space-y-4">
        <div class="md-card-tonal p-5 flex flex-col items-center text-center space-y-4">
          <!-- Status Badge -->
          <span
            class="inline-flex items-center gap-1.5 px-3.5 py-1 rounded-full md-label-medium"
            :class="qrStatusBadge.tone"
          >
            <Loader2
              v-if="qrState === 'waitingForScan' || qrState === 'waitingForConfirm'"
              class="w-3.5 h-3.5 animate-spin"
            />
            <CheckCircle2 v-else-if="qrState === 'confirmed'" class="w-3.5 h-3.5" />
            <AlertCircle v-else-if="qrTerminal" class="w-3.5 h-3.5" />
            <span>{{ qrStatusBadge.text }}</span>
          </span>

          <!-- QR Code Display Frame -->
          <div
            class="relative w-52 h-52 rounded-2xl bg-white p-3 shadow-[var(--md-elevation-1)] flex items-center justify-center overflow-hidden"
          >
            <img
              v-if="qrDataUri"
              :src="qrDataUri"
              alt="QQ 登录二维码"
              class="w-full h-full object-contain select-none"
              :class="qrTerminal ? 'opacity-25 blur-[1px]' : ''"
            />

            <div
              v-else
              class="flex flex-col items-center justify-center gap-2 text-slate-500 px-3"
            >
              <QrCode class="w-12 h-12 opacity-45" />
              <span class="text-xs leading-relaxed">
                使用手机 QQ 扫一扫授权登录 NTQQ {{ clientOpts.subProtocol }} 协议端
              </span>
            </div>

            <!-- Clickable Refresh Overlay when Expired / Canceled / Error -->
            <button
              v-if="qrDataUri && qrTerminal"
              type="button"
              class="absolute inset-0 bg-slate-900/60 text-white flex flex-col items-center justify-center gap-2 p-3 cursor-pointer transition hover:bg-slate-900/70"
              :disabled="qrLoading"
              @click="startQrLogin"
            >
              <RefreshCw class="w-7 h-7" :class="qrLoading ? 'animate-spin' : ''" />
              <span class="text-xs font-medium">{{ qrStatusBadge.text }}</span>
            </button>
          </div>

          <p class="md-body-small text-md-on-surface-variant max-w-md">
            打开手机 QQ「扫一扫」扫描二维码并点击确认登录。二维码默认有效期约
            {{ qrExpiresIn }} 秒，状态每 2 秒自动同步。
          </p>

          <div class="flex flex-wrap items-center justify-center gap-2.5">
            <button
              type="button"
              class="md-btn-filled"
              :disabled="qrLoading"
              @click="startQrLogin"
            >
              <RefreshCw v-if="qrDataUri" class="w-4 h-4" :class="qrLoading ? 'animate-spin' : ''" />
              <QrCode v-else class="w-4 h-4" />
              <span>
                {{
                  qrLoading
                    ? '正在请求二维码...'
                    : qrDataUri
                      ? '刷新登录二维码'
                      : '获取登录二维码'
                }}
              </span>
            </button>

            <button
              type="button"
              class="md-btn-text"
              @click="handleClose"
            >
              关闭
            </button>
          </div>
        </div>
      </div>

      <!-- ==================== MODE 2: PASSWORD LOGIN ==================== -->
      <div v-else-if="activeMode === 'password'" class="space-y-4">
        <!-- Step A: Credentials Input -->
        <form
          v-if="pwdStep === 'idle' || pwdStep === 'failed' || pwdStep === 'expired'"
          class="space-y-4"
          @submit.prevent="submitPasswordStart"
        >
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">
                QQ 号 (UIN) <span class="text-md-error">*</span>
              </label>
              <input
                v-model="pwdForm.uinInput"
                type="text"
                inputmode="numeric"
                autocomplete="username"
                placeholder="例如 123456789"
                class="md-input font-mono"
              />
            </div>

            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">
                QQ 登录密码 <span class="text-md-error">*</span>
              </label>
              <div class="relative">
                <input
                  v-model="pwdForm.password"
                  :type="showPassword ? 'text' : 'password'"
                  autocomplete="current-password"
                  placeholder="输入密码（仅用于换取令牌，绝不明文落盘）"
                  class="md-input !pr-10"
                />
                <button
                  type="button"
                  class="md-icon-btn !w-8 !h-8 absolute right-1 top-1/2 -translate-y-1/2"
                  :title="showPassword ? '隐藏密码' : '显示密码'"
                  @click="showPassword = !showPassword"
                >
                  <EyeOff v-if="showPassword" class="w-4 h-4" />
                  <Eye v-else class="w-4 h-4" />
                </button>
              </div>
            </div>
          </div>

          <div class="flex items-center justify-end gap-2 pt-1">
            <button type="button" class="md-btn-text" @click="handleClose">
              取消
            </button>
            <button
              type="submit"
              class="md-btn-filled"
              :disabled="pwdSubmitting"
            >
              <Loader2 v-if="pwdSubmitting" class="w-4 h-4 animate-spin" />
              <KeyRound v-else class="w-4 h-4" />
              <span>{{ pwdSubmitting ? '正在验证登录...' : '发起密码登录' }}</span>
            </button>
          </div>
        </form>

        <!-- Step B: Manual Slider Captcha Ticket Callback -->
        <form
          v-else-if="pwdStep === 'needCaptcha'"
          class="md-card-tonal p-5 space-y-4"
          @submit.prevent="submitCaptchaTicket"
        >
          <div class="flex items-start gap-3">
            <ShieldAlert class="w-5 h-5 text-md-primary shrink-0 mt-0.5" />
            <div class="space-y-1">
              <div class="md-title-medium">安全滑块验证（人工回填票据）</div>
              <p class="md-body-small text-md-on-surface-variant leading-relaxed">
                在新标签页完成滑块验证后，从浏览器开发者工具网络请求粘贴 ticket 与 randstr
              </p>
              <p v-if="pwdMessage" class="md-body-small text-md-primary">
                {{ pwdMessage }}
              </p>
            </div>
          </div>

          <div class="flex flex-wrap items-center gap-2.5">
            <a
              v-if="safeCaptchaUrl"
              :href="safeCaptchaUrl"
              target="_blank"
              rel="noopener noreferrer"
              class="md-btn-tonal"
            >
              <ExternalLink class="w-4 h-4" />
              <span>在新标签页打开滑块验证页面</span>
            </a>
            <span
              v-else
              class="md-body-small text-md-error"
            >
              服务端未返回有效验证链接，请返回重试或改用手机扫码登录
            </span>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">
                验证票据 (ticket) <span class="text-md-error">*</span>
              </label>
              <input
                v-model="captchaForm.ticket"
                type="text"
                placeholder="粘贴验证响应中的 ticket"
                class="md-input font-mono !text-xs"
              />
            </div>

            <div class="space-y-1">
              <label class="md-label-medium text-md-on-surface-variant">
                随机串 (randStr) <span class="text-md-error">*</span>
              </label>
              <input
                v-model="captchaForm.randStr"
                type="text"
                placeholder="粘贴验证响应中的 randstr（如 @xxx）"
                class="md-input font-mono !text-xs"
              />
            </div>
          </div>

          <div class="flex flex-wrap items-center justify-between gap-2 pt-1">
            <button
              type="button"
              class="md-btn-text"
              :disabled="submittingCaptcha"
              @click="resetPasswordFlow"
            >
              返回修改账号密码
            </button>

            <button
              type="submit"
              class="md-btn-filled"
              :disabled="submittingCaptcha"
            >
              <Loader2 v-if="submittingCaptcha" class="w-4 h-4 animate-spin" />
              <span>{{ submittingCaptcha ? '正在提交票据...' : '提交验证票据' }}</span>
            </button>
          </div>
        </form>

        <!-- Step C: New-Device QR Verification Polling -->
        <div
          v-else-if="pwdStep === 'needNewDeviceQr' || pwdStep === 'waitingForConfirm'"
          class="md-card-tonal p-5 flex flex-col items-center text-center space-y-4"
        >
          <span
            class="inline-flex items-center gap-1.5 px-3.5 py-1 rounded-full bg-md-primary-container text-md-on-primary-container md-label-medium"
          >
            <Loader2 class="w-3.5 h-3.5 animate-spin" />
            <span>等待手机 QQ 扫码确认新设备登录...</span>
          </span>

          <div
            v-if="newDeviceQrDataUri"
            class="w-48 h-48 rounded-2xl bg-white p-3 shadow-[var(--md-elevation-1)] flex items-center justify-center"
          >
            <img
              :src="newDeviceQrDataUri"
              alt="新设备安全验证二维码"
              class="w-full h-full object-contain select-none"
            />
          </div>

          <p class="md-body-small text-md-on-surface-variant max-w-md leading-relaxed">
            {{ pwdMessage || '请使用登录该 QQ 号的手机客户端扫描二维码完成新设备安全认证，状态每 2 秒自动同步。' }}
          </p>

          <div class="flex flex-wrap items-center justify-center gap-2.5">
            <a
              v-if="safeVerifyUrl"
              :href="safeVerifyUrl"
              target="_blank"
              rel="noopener noreferrer"
              class="md-btn-outlined !h-9 !px-4"
            >
              <ExternalLink class="w-4 h-4" />
              <span>在新标签页打开验证链接</span>
            </a>

            <button
              type="button"
              class="md-btn-text"
              @click="resetPasswordFlow"
            >
              返回重新登录
            </button>
          </div>
        </div>
      </div>

      <!-- ==================== MODE 3: PRE-CREATE OFFLINE ==================== -->
      <form
        v-else
        class="space-y-4"
        @submit.prevent="submitCreateOffline"
      >
        <div class="md-card-tonal p-4 space-y-1.5">
          <div class="md-title-small">适用场景说明</div>
          <p class="md-body-small text-md-on-surface-variant leading-relaxed">
            预先注册离线 QQ 实例条目（<code class="font-mono">autoConnect: false</code>），便于提前配置 OneBot v11 HTTP/WebSocket 监听端口，或在数据目录已有持久化 <code class="font-mono">keystore.json</code> 时直接点击实例卡片上的「连接上线」恢复会话。
          </p>
          <p
            v-if="presetBotId"
            class="md-body-small text-md-primary font-medium pt-1"
          >
            提示：实例 #{{ presetBotId }} 已存在；如需刷新登录态，请切换到上方「手机扫码登录」或「账号密码登录」。
          </p>
        </div>

        <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <div class="space-y-1">
            <label class="md-label-medium text-md-on-surface-variant">
              QQ 号 / 实例数字 ID（推荐填写 QQ 号）
            </label>
            <input
              v-model="clientOpts.botIdInput"
              type="text"
              inputmode="numeric"
              placeholder="例如 123456789（留空自动分配）"
              class="md-input font-mono"
            />
          </div>

          <div class="space-y-1">
            <label class="md-label-medium text-md-on-surface-variant">
              显示昵称（可选）
            </label>
            <input
              v-model="clientOpts.nickname"
              type="text"
              placeholder="例如 XBot-QQ主号"
              class="md-input"
            />
          </div>
        </div>

        <div class="md-card-outlined p-4 space-y-3.5">
          <div class="space-y-1.5">
            <label class="md-label-medium text-md-on-surface-variant">
              NTQQ 协议端类型 (subProtocol)
            </label>
            <div class="md-segmented">
              <button
                v-for="sp in SUB_PROTOCOLS"
                :key="sp.id"
                type="button"
                class="md-segmented-item !h-8 !px-3.5 !text-xs"
                :class="
                  clientOpts.subProtocol === sp.id ? 'md-segmented-active' : ''
                "
                @click="selectSubProtocol(sp.id)"
              >
                {{ sp.label }}
              </button>
            </div>
          </div>

          <div class="space-y-1">
            <label class="md-label-medium text-md-on-surface-variant">
              设备名称 (deviceName)
            </label>
            <input
              v-model="clientOpts.deviceName"
              type="text"
              placeholder="XBot-Linux"
              class="md-input font-mono !text-xs"
            />
          </div>

          <div class="space-y-1.5">
            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div class="space-y-1">
                <label class="md-label-medium text-md-on-surface-variant">
                  签名服务 URL（signServerUrl，可选）
                </label>
                <input
                  v-model="clientOpts.signServerUrl"
                  type="text"
                  :placeholder="`留空默认使用本地容器 ${DEFAULT_LOCAL_SIGN_URL}`"
                  class="md-input font-mono !text-xs"
                />
              </div>

              <div class="space-y-1">
                <label class="md-label-medium text-md-on-surface-variant">
                  签名鉴权令牌（signServerToken，可选）
                </label>
                <div class="relative">
                  <input
                    v-model="clientOpts.signServerToken"
                    :type="showSignToken ? 'text' : 'password'"
                    autocomplete="off"
                    placeholder="留空无鉴权；支持 /sec-sign Bearer Token"
                    class="md-input font-mono !text-xs !pr-9"
                  />
                  <button
                    type="button"
                    class="md-icon-btn !w-7 !h-7 absolute right-1 top-1/2 -translate-y-1/2"
                    :title="showSignToken ? '隐藏签名令牌' : '显示签名令牌'"
                    @click="showSignToken = !showSignToken"
                  >
                    <EyeOff v-if="showSignToken" class="w-3.5 h-3.5" />
                    <Eye v-else class="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            </div>

            <p class="md-body-small text-md-on-surface-variant leading-relaxed">
              留空默认使用本地 <code class="font-mono">ntqq-sign</code> 容器（<code class="font-mono">{{ DEFAULT_LOCAL_SIGN_URL }}</code>）并自动同步 <code class="font-mono">AppInfo</code> 协议版本；外部 <code class="font-mono">/sec-sign</code> 端点可通过 <code class="font-mono">signServerToken</code> 配置 Bearer 鉴权。
            </p>
          </div>

          <label
            class="flex items-center justify-between gap-3 p-3 rounded-xl bg-md-surface-container"
          >
            <div>
              <div class="md-title-small">启用 IPv6 接入点 (useIpv6)</div>
              <div class="md-body-small text-md-on-surface-variant">
                后续连接 MSF 服务器时优先使用 IPv6 通道
              </div>
            </div>
            <input v-model="clientOpts.useIpv6" type="checkbox" class="md-switch" />
          </label>
        </div>

        <div class="flex items-center justify-end gap-2 pt-1">
          <button type="button" class="md-btn-text" @click="handleClose">
            取消
          </button>
          <button
            type="submit"
            class="md-btn-filled"
            :disabled="creatingOffline"
          >
            {{ creatingOffline ? '正在创建...' : '预建离线 QQ 实例' }}
          </button>
        </div>
      </form>
    </div>
  </div>
</template>
