<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import { Check, RefreshCw, Save, Trash2 } from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { PasswordRuleCheck, StorageSnapshot } from '../api/types'
import MdColorPicker from '../components/MdColorPicker.vue'
import MdDialog from '../components/MdDialog.vue'
import MdPasswordField from '../components/MdPasswordField.vue'
import MdSelect, { type SelectOption } from '../components/MdSelect.vue'
import {
  appStore,
  ensureAccountsLoaded,
  loadGlobalSettings,
  pushToast,
  refreshAuthState,
  saveAppearance,
  saveGlobalSettings,
} from '../stores/app'
import { formatBytes, formatProtocolTag } from '../utils/format'

type AccountCleanupCategory = 'all' | 'messages' | 'media' | 'reactions'

const seedPresets = [
  { name: 'Google Blue', hex: '#0b57d0' },
  { name: 'Teal Cyan', hex: '#006a6a' },
  { name: 'Emerald', hex: '#146c2e' },
  { name: 'Iris Violet', hex: '#65558f' },
  { name: 'Coral Rose', hex: '#984061' },
  { name: 'Amber Gold', hex: '#855300' },
]

const categoryLabels: Record<AccountCleanupCategory, string> = {
  all: '全部存储数据',
  messages: '消息记录',
  media: '媒体索引',
  reactions: '表情回应',
}

const cleanupCategoryOptions: SelectOption<AccountCleanupCategory>[] = [
  { value: 'all', label: '全部数据' },
  { value: 'messages', label: '仅消息' },
  { value: 'media', label: '仅媒体' },
  { value: 'reactions', label: '仅回应' },
]

const isPresetAccent = computed(() =>
  seedPresets.some(
    (p) => p.hex.toLowerCase() === appStore.appearance.accent.toLowerCase(),
  ),
)

// Global QQ Sign Settings state
const qqSignForm = reactive({
  signServerUrl: '',
  signServerToken: '',
  clearSignServerToken: false,
})
const savingGlobalSign = ref(false)

const qqGlobalMeta = computed(() => appStore.globalSettings?.qq ?? null)

const qqSignSourceLabel = computed(() => {
  const src = qqGlobalMeta.value?.effectiveSource
  if (src === 'global') return '全局配置'
  if (src === 'env') return '环境变量'
  return '内置默认'
})

const qqSignUrlPlaceholder = computed(() => {
  const meta = qqGlobalMeta.value
  if (!meta) return 'http://127.0.0.1:13006/api/sign'
  if (meta.envSignServerUrl) return `留空回落环境变量：${meta.envSignServerUrl}`
  return `留空回落内置默认：${meta.defaultSignServerUrl}`
})

const hasSavedGlobalSignToken = computed(() => {
  const meta = qqGlobalMeta.value
  if (!meta || !meta.hasSignServerToken || qqSignForm.clearSignServerToken) return false
  return qqSignForm.signServerUrl.trim() === meta.signServerUrl.trim()
})

function syncQqSignFormFromStore() {
  const meta = appStore.globalSettings?.qq
  if (!meta) return
  qqSignForm.signServerUrl = meta.signServerUrl || ''
  qqSignForm.signServerToken = ''
  qqSignForm.clearSignServerToken = false
}

async function submitGlobalSignSettings() {
  savingGlobalSign.value = true
  try {
    const res = await saveGlobalSettings({
      qq: {
        signServerUrl: qqSignForm.signServerUrl.trim(),
        signServerToken: qqSignForm.signServerToken.trim() || undefined,
        clearSignServerToken: qqSignForm.clearSignServerToken,
      },
    })
    syncQqSignFormFromStore()
    pushToast(res.message || '全局签名配置已保存', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '保存全局签名配置失败', 'error')
  } finally {
    savingGlobalSign.value = false
  }
}

async function resetGlobalSignSettings() {
  qqSignForm.signServerUrl = ''
  qqSignForm.signServerToken = ''
  qqSignForm.clearSignServerToken = true
  await submitGlobalSignSettings()
}

// Global Telegram Settings state
const savingGlobalTg = ref(false)
const tgForm = reactive({
  apiId: '',
  apiHash: '',
  clearApiHash: false,
  proxyUrl: '',
  botApiBaseUrl: '',
})

const tgGlobalMeta = computed(() => appStore.globalSettings?.telegram ?? null)

const tgApiSourceLabel = computed(() => {
  const src = tgGlobalMeta.value?.effectiveApiSource
  if (src === 'global') return '全局配置'
  if (src === 'env') return '环境变量'
  return '未配置'
})

const hasSavedGlobalTgHash = computed(() => {
  const meta = tgGlobalMeta.value
  if (!meta || !meta.hasApiHash || tgForm.clearApiHash) return false
  return Number(tgForm.apiId.trim() || 0) === meta.apiId
})

function syncTgFormFromStore() {
  const meta = appStore.globalSettings?.telegram
  if (!meta) return
  tgForm.apiId = meta.apiId > 0 ? String(meta.apiId) : ''
  tgForm.apiHash = ''
  tgForm.clearApiHash = false
  tgForm.proxyUrl = meta.proxyUrl || ''
  tgForm.botApiBaseUrl = meta.botApiBaseUrl || ''
}

async function submitGlobalTgSettings() {
  const rawId = tgForm.apiId.trim()
  let parsedId = 0
  if (rawId) {
    const n = Number(rawId)
    if (!Number.isInteger(n) || n <= 0) {
      pushToast('Telegram API ID 必须为正整数', 'error')
      return
    }
    parsedId = n
  }
  savingGlobalTg.value = true
  try {
    const res = await saveGlobalSettings({
      telegram: {
        apiId: parsedId,
        apiHash: tgForm.apiHash.trim() || undefined,
        clearApiHash: tgForm.clearApiHash,
        proxyUrl: tgForm.proxyUrl.trim(),
        botApiBaseUrl: tgForm.botApiBaseUrl.trim(),
      },
    })
    syncTgFormFromStore()
    pushToast(res.message || 'Telegram 全局配置已保存', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '保存 Telegram 全局配置失败', 'error')
  } finally {
    savingGlobalTg.value = false
  }
}

async function resetGlobalTgSettings() {
  tgForm.apiId = ''
  tgForm.apiHash = ''
  tgForm.clearApiHash = true
  tgForm.proxyUrl = ''
  tgForm.botApiBaseUrl = ''
  await submitGlobalTgSettings()
}

// Password & TOTP state
const oldPassword = ref('')
const newPassword = ref('')
const strengthRules = ref<PasswordRuleCheck[]>([])
const strengthValid = ref(false)
const changingPwd = ref(false)

const totpEnabled = ref(false)
const totpSetup = ref<{ secret: string; otpauthUrl: string; qrSvg: string } | null>(null)
const totpCode = ref('')
const recoveryCodes = ref<string[]>([])
const showDisableTotpPrompt = ref(false)
const disableTotpPassword = ref('')
const disableTotpCode = ref('')
const disablingTotp = ref(false)

// Storage state
const storage = ref<StorageSnapshot | null>(null)
const loadingStorage = ref(false)
const selectedCategory = reactive<Record<string, AccountCleanupCategory>>({})
const cleanupConfirm = ref<{
  scope: 'temporary' | 'account'
  botId?: string
  nickname?: string
  category: AccountCleanupCategory
} | null>(null)
const cleaningUp = ref(false)

async function checkStrength() {
  if (!newPassword.value) {
    strengthRules.value = []
    strengthValid.value = false
    return
  }
  try {
    const res = await apiFetch<{
      valid: boolean
      rules: PasswordRuleCheck[]
    }>('/api/auth/check-strength', {
      method: 'POST',
      body: JSON.stringify({ password: newPassword.value }),
    })
    strengthValid.value = res.valid
    strengthRules.value = res.rules || []
  } catch {
    // ignore
  }
}

async function submitPasswordChange() {
  if (!oldPassword.value || !newPassword.value) {
    pushToast('请完整填写当前密码与新密码', 'error')
    return
  }
  changingPwd.value = true
  try {
    await apiFetch('/api/auth/change-password', {
      method: 'POST',
      body: JSON.stringify({
        oldPassword: oldPassword.value,
        newPassword: newPassword.value,
      }),
    })
    appStore.mustChangePassword = false
    oldPassword.value = ''
    newPassword.value = ''
    strengthRules.value = []
    strengthValid.value = false
    pushToast('管理员密码已更新', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '修改密码失败', 'error')
  } finally {
    changingPwd.value = false
  }
}

async function loadAuthAndStorage() {
  loadingStorage.value = true
  try {
    const [authRes, storeRes] = await Promise.all([
      refreshAuthState(),
      apiFetch<StorageSnapshot>('/api/system/storage'),
      ensureAccountsLoaded(),
      loadGlobalSettings(),
    ])
    syncQqSignFormFromStore()
    syncTgFormFromStore()
    if (authRes) {
      totpEnabled.value = authRes.totpEnabled
    }
    storage.value = storeRes
    for (const acc of storeRes.accounts) {
      if (!selectedCategory[acc.botId]) {
        selectedCategory[acc.botId] = 'all'
      }
    }
  } catch {
    // ignore
  } finally {
    loadingStorage.value = false
  }
}

async function beginTotpSetup() {
  try {
    totpSetup.value = await apiFetch<{
      secret: string
      otpauthUrl: string
      qrSvg: string
    }>('/api/auth/totp/begin', { method: 'POST' })
    recoveryCodes.value = []
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '初始化 TOTP 失败', 'error')
  }
}

async function confirmTotpSetup() {
  if (!totpCode.value.trim()) return
  try {
    const res = await apiFetch<{ recoveryCodes: string[] }>('/api/auth/totp/confirm', {
      method: 'POST',
      body: JSON.stringify({ code: totpCode.value.trim() }),
    })
    totpEnabled.value = true
    totpSetup.value = null
    totpCode.value = ''
    recoveryCodes.value = res.recoveryCodes || []
    pushToast('两步验证已启用，请妥善保存恢复码', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '验证码校验未通过', 'error')
  }
}

function cancelDisableTotpPrompt() {
  showDisableTotpPrompt.value = false
  disableTotpPassword.value = ''
  disableTotpCode.value = ''
}

async function disableTotp() {
  const password = disableTotpPassword.value
  const code = disableTotpCode.value.trim()
  if (!password && !code) {
    pushToast('请输入管理员密码或 6 位动态验证码', 'error')
    return
  }
  disablingTotp.value = true
  try {
    await apiFetch('/api/auth/totp/disable', {
      method: 'POST',
      body: JSON.stringify({
        password: password || undefined,
        code: code || undefined,
      }),
    })
    totpEnabled.value = false
    totpSetup.value = null
    recoveryCodes.value = []
    cancelDisableTotpPrompt()
    pushToast('已关闭两步验证', 'info')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '关闭两步验证失败', 'error')
  } finally {
    disablingTotp.value = false
  }
}

async function executeCleanup() {
  if (!cleanupConfirm.value) return
  const target = cleanupConfirm.value
  cleaningUp.value = true
  try {
    await apiFetch('/api/system/storage/cleanup', {
      method: 'POST',
      body: JSON.stringify({
        scope: target.scope,
        botId: target.botId,
        category: target.scope === 'account' ? target.category : undefined,
      }),
    })
    cleanupConfirm.value = null
    await loadAuthAndStorage()
    pushToast('存储清理已完成', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '清理失败', 'error')
  } finally {
    cleaningUp.value = false
  }
}

onMounted(async () => {
  await loadAuthAndStorage()
})
</script>

<template>
  <div class="space-y-5">
    <!-- 1. Appearance (MD3 Tonal List) -->
    <section class="space-y-2.5">
      <h2 class="md-title px-1">外观</h2>

      <div class="md-list">
        <div class="md-list-row flex-wrap">
          <div>
            <div class="md-body font-medium">主题模式</div>
            <div class="md-caption">切换浅色、深色或跟随系统</div>
          </div>
          <div class="md-segmented">
            <button
              type="button"
              class="md-segmented-item"
              :class="appStore.appearance.mode === 'system' ? 'md-segmented-active' : ''"
              @click="saveAppearance({ mode: 'system' })"
            >
              系统
            </button>
            <button
              type="button"
              class="md-segmented-item"
              :class="appStore.appearance.mode === 'light' ? 'md-segmented-active' : ''"
              @click="saveAppearance({ mode: 'light' })"
            >
              浅色
            </button>
            <button
              type="button"
              class="md-segmented-item"
              :class="appStore.appearance.mode === 'dark' ? 'md-segmented-active' : ''"
              @click="saveAppearance({ mode: 'dark' })"
            >
              深色
            </button>
          </div>
        </div>

        <div class="md-list-row flex-wrap">
          <div>
            <div class="md-body font-medium">动态主色</div>
            <div class="md-caption">基于种子色自动生成 MD3 明暗色阶</div>
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <button
              v-for="preset in seedPresets"
              :key="preset.hex"
              type="button"
              class="w-7 h-7 rounded-full flex items-center justify-center border-2 transition cursor-pointer"
              :class="
                appStore.appearance.accent.toLowerCase() === preset.hex
                  ? 'border-md-on-surface scale-110'
                  : 'border-transparent hover:scale-105'
              "
              :style="{ backgroundColor: preset.hex }"
              :title="preset.name"
              @click="saveAppearance({ accent: preset.hex })"
            >
              <Check
                v-if="appStore.appearance.accent.toLowerCase() === preset.hex"
                class="w-3.5 h-3.5 text-white"
              />
            </button>
            <MdColorPicker
              :model-value="appStore.appearance.accent"
              :active="!isPresetAccent"
              @change="(hex) => saveAppearance({ accent: hex })"
            />
          </div>
        </div>

        <label class="md-list-row cursor-pointer">
          <div>
            <div class="md-body font-medium">OLED 纯黑背景</div>
            <div class="md-caption">深色模式下将底层画布设为纯黑</div>
          </div>
          <input
            :checked="appStore.appearance.pureBlack"
            type="checkbox"
            class="md-switch"
            @change="saveAppearance({ pureBlack: ($event.target as HTMLInputElement).checked })"
          />
        </label>

        <label class="md-list-row cursor-pointer">
          <div>
            <div class="md-body font-medium">展开侧边导航栏</div>
            <div class="md-caption">关闭时使用紧凑图标侧栏 (Navigation Rail)</div>
          </div>
          <input
            :checked="appStore.appearance.sidebarPinned"
            type="checkbox"
            class="md-switch"
            @change="saveAppearance({ sidebarPinned: ($event.target as HTMLInputElement).checked })"
          />
        </label>
      </div>
    </section>

    <!-- 2. Global QQ Sign Server Settings -->
    <section class="space-y-2.5">
      <div class="flex flex-wrap items-center justify-between gap-2 px-1">
        <div class="flex items-center gap-2">
          <h2 class="md-title">QQ 签名服务</h2>
          <span
            v-if="qqGlobalMeta"
            class="md-badge"
            :class="qqGlobalMeta.effectiveSource === 'global' ? 'md-badge-tonal' : 'md-badge-neutral'"
          >
            当前生效：{{ qqSignSourceLabel }}
          </span>
        </div>
        <span
          v-if="qqGlobalMeta"
          class="md-caption font-mono truncate max-w-full"
          :title="qqGlobalMeta.effectiveSignServerUrl"
        >
          {{ qqGlobalMeta.effectiveSignServerUrl }}
        </span>
      </div>

      <div class="md-list">
        <form class="p-4.5 space-y-3.5" @submit.prevent="submitGlobalSignSettings">
          <div class="space-y-0.5">
            <div class="md-body font-medium">全局默认签名地址与 Token</div>
            <p class="md-caption leading-relaxed">
              当 QQ 实例未单独填写签名地址时默认使用此配置（优先级：实例自定义 &gt; 全局配置 &gt; 环境变量 <code class="font-mono">XBOT_QQ_SIGN_URL</code> &gt; 内置默认），保存后立即生效，无需重启容器。
            </p>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div class="space-y-1">
              <label class="md-caption block">全局签名服务 URL</label>
              <input
                v-model="qqSignForm.signServerUrl"
                type="text"
                class="md-field md-field-sm font-mono"
                :placeholder="qqSignUrlPlaceholder"
              />
            </div>

            <div class="space-y-1">
              <div class="flex items-center justify-between gap-2">
                <label class="md-caption block">全局签名 Token（可选）</label>
                <button
                  v-if="qqGlobalMeta?.hasSignServerToken && !qqSignForm.clearSignServerToken"
                  type="button"
                  class="text-xs text-md-error hover:underline cursor-pointer"
                  @click="
                    qqSignForm.clearSignServerToken = true;
                    qqSignForm.signServerToken = ''
                  "
                >
                  清除已保存 Token
                </button>
                <span
                  v-else-if="qqSignForm.clearSignServerToken"
                  class="text-xs text-md-warn"
                >
                  保存后将清除 Token
                </span>
              </div>
              <MdPasswordField
                v-model="qqSignForm.signServerToken"
                size="sm"
                mono
                :placeholder="hasSavedGlobalSignToken ? '已保存，留空不变' : 'Bearer Token（留空不使用）'"
                @update:model-value="qqSignForm.clearSignServerToken = false"
              />
            </div>
          </div>

          <div class="flex flex-wrap items-center justify-between gap-2 pt-1">
            <div class="md-caption">
              <template v-if="qqGlobalMeta?.envSignServerUrl">
                检测到环境变量：<code class="font-mono">{{ qqGlobalMeta.envSignServerUrl }}</code>
              </template>
              <template v-else>
                兼容经典 Lagrange <code class="font-mono">/api/sign</code> 与 Milky <code class="font-mono">/sec-sign</code> 端点
              </template>
            </div>

            <div class="flex items-center gap-2">
              <button
                v-if="qqGlobalMeta && (qqGlobalMeta.signServerUrl || qqGlobalMeta.hasSignServerToken)"
                type="button"
                class="md-btn-text md-btn-sm"
                :disabled="savingGlobalSign"
                @click="resetGlobalSignSettings"
              >
                恢复默认
              </button>
              <button
                type="submit"
                class="md-btn-filled md-btn-sm"
                :disabled="savingGlobalSign"
              >
                <Save class="w-3.5 h-3.5" />
                <span>{{ savingGlobalSign ? '保存中...' : '保存全局签名' }}</span>
              </button>
            </div>
          </div>
        </form>
      </div>
    </section>

    <!-- 2b. Global Telegram Settings -->
    <section class="space-y-2.5">
      <div class="flex flex-wrap items-center justify-between gap-2 px-1">
        <div class="flex items-center gap-2">
          <h2 class="md-title">Telegram 全局配置</h2>
          <span
            v-if="tgGlobalMeta"
            class="md-badge"
            :class="tgGlobalMeta.effectiveApiSource === 'global' ? 'md-badge-tonal' : 'md-badge-neutral'"
          >
            API 凭证：{{ tgApiSourceLabel }}
          </span>
        </div>
        <span
          v-if="tgGlobalMeta?.effectiveApiId"
          class="md-caption font-mono truncate max-w-full"
        >
          api_id={{ tgGlobalMeta.effectiveApiId }}
        </span>
      </div>

      <div class="md-list">
        <form class="p-4.5 space-y-3.5" @submit.prevent="submitGlobalTgSettings">
          <div class="space-y-0.5">
            <div class="md-body font-medium">全局默认 API ID / API Hash 与代理</div>
            <p class="md-caption leading-relaxed">
              用于 Telegram 个人账号（MTProto）默认凭证（可在 <code class="font-mono">my.telegram.org</code> 申请）及 Telegram Bot / 个人号共用默认代理，单实例可单独覆盖，保存后立即生效。
            </p>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div class="space-y-1">
              <label class="md-caption block">API ID (app_id)</label>
              <input
                v-model="tgForm.apiId"
                type="text"
                inputmode="numeric"
                class="md-field md-field-sm font-mono"
                :placeholder="tgGlobalMeta?.envApiId ? `留空回落环境变量：${tgGlobalMeta.envApiId}` : '例如 2040'"
              />
            </div>

            <div class="space-y-1">
              <div class="flex items-center justify-between gap-2">
                <label class="md-caption block">API Hash (app_hash)</label>
                <button
                  v-if="tgGlobalMeta?.hasApiHash && !tgForm.clearApiHash"
                  type="button"
                  class="text-xs text-md-error hover:underline cursor-pointer"
                  @click="
                    tgForm.clearApiHash = true;
                    tgForm.apiHash = ''
                  "
                >
                  清除已保存 Hash
                </button>
                <span v-else-if="tgForm.clearApiHash" class="text-xs text-md-warn">
                  保存后将清除 Hash
                </span>
              </div>
              <MdPasswordField
                v-model="tgForm.apiHash"
                size="sm"
                mono
                :placeholder="hasSavedGlobalTgHash ? '已保存，留空不变' : '32 位十六进制 api_hash'"
                @update:model-value="tgForm.clearApiHash = false"
              />
            </div>

            <div class="space-y-1">
              <label class="md-caption block">全局默认代理 URL（可选）</label>
              <input
                v-model="tgForm.proxyUrl"
                type="text"
                class="md-field md-field-sm font-mono"
                :placeholder="tgGlobalMeta?.envProxyUrl ? `留空回落环境变量：${tgGlobalMeta.envProxyUrl}` : '例如 socks5://127.0.0.1:1080'"
              />
            </div>

            <div class="space-y-1">
              <label class="md-caption block">全局 Bot API 地址（可选）</label>
              <input
                v-model="tgForm.botApiBaseUrl"
                type="text"
                class="md-field md-field-sm font-mono"
                :placeholder="tgGlobalMeta?.envBotApiBaseUrl ? `留空回落环境变量：${tgGlobalMeta.envBotApiBaseUrl}` : `留空默认：${tgGlobalMeta?.defaultBotApiBaseUrl || 'https://api.telegram.org'}`"
              />
            </div>
          </div>

          <div class="flex flex-wrap items-center justify-between gap-2 pt-1">
            <div class="md-caption">
              环境变量：<code class="font-mono">XBOT_TG_API_ID</code> / <code class="font-mono">XBOT_TG_API_HASH</code> / <code class="font-mono">XBOT_TG_PROXY_URL</code>（个人号仅支持 <code class="font-mono">socks5://</code>）
            </div>

            <div class="flex items-center gap-2">
              <button
                v-if="tgGlobalMeta && (tgGlobalMeta.apiId > 0 || tgGlobalMeta.hasApiHash || tgGlobalMeta.proxyUrl || tgGlobalMeta.botApiBaseUrl)"
                type="button"
                class="md-btn-text md-btn-sm"
                :disabled="savingGlobalTg"
                @click="resetGlobalTgSettings"
              >
                恢复默认
              </button>
              <button
                type="submit"
                class="md-btn-filled md-btn-sm"
                :disabled="savingGlobalTg"
              >
                <Save class="w-3.5 h-3.5" />
                <span>{{ savingGlobalTg ? '保存中...' : '保存 Telegram 配置' }}</span>
              </button>
            </div>
          </div>
        </form>
      </div>
    </section>

    <!-- 3. Security: Password & 2FA -->
    <section class="space-y-2.5">
      <h2 class="md-title px-1">安全</h2>

      <div class="md-list">
        <!-- Password Form -->
        <form class="p-4.5 space-y-3.5" @submit.prevent="submitPasswordChange">
          <div class="md-body font-medium">修改管理员密码</div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <MdPasswordField
              v-model="oldPassword"
              size="sm"
              autocomplete="current-password"
              placeholder="当前密码"
            />
            <MdPasswordField
              v-model="newPassword"
              size="sm"
              autocomplete="new-password"
              placeholder="新密码（至少 8 位）"
              @input="checkStrength"
            />
          </div>

          <div v-if="strengthRules.length > 0" class="flex flex-wrap gap-1.5">
            <span
              v-for="r in strengthRules"
              :key="r.id"
              class="md-badge"
              :class="r.passed ? 'md-badge-ok' : 'md-badge-neutral'"
            >
              {{ r.passed ? '✓' : '·' }} {{ r.label }}
            </span>
          </div>

          <div class="flex justify-end">
            <button
              type="submit"
              class="md-btn-filled md-btn-sm"
              :disabled="changingPwd || !strengthValid"
            >
              {{ changingPwd ? '保存中...' : '更新密码' }}
            </button>
          </div>
        </form>

        <!-- TOTP 2FA -->
        <div class="p-4.5 space-y-3.5">
          <div class="flex items-center justify-between gap-3">
            <div>
              <div class="flex items-center gap-2">
                <span class="md-body font-medium">两步验证 (TOTP)</span>
                <span
                  class="md-badge"
                  :class="totpEnabled ? 'md-badge-ok' : 'md-badge-neutral'"
                >
                  {{ totpEnabled ? '已启用' : '未启用' }}
                </span>
              </div>
              <div class="md-caption mt-0.5">支持 Google Authenticator / 1Password 等标准验证器</div>
            </div>

            <button
              v-if="!totpEnabled && !totpSetup"
              type="button"
              class="md-btn-tonal md-btn-sm"
              @click="beginTotpSetup"
            >
              启用
            </button>
            <button
              v-else-if="totpEnabled && !showDisableTotpPrompt"
              type="button"
              class="md-btn-danger md-btn-sm"
              @click="showDisableTotpPrompt = true"
            >
              停用
            </button>
          </div>

          <div v-if="totpSetup" class="md-pane-high p-3.5 flex flex-col sm:flex-row items-center gap-4">
            <div class="w-32 h-32 bg-white p-2 rounded-xl shrink-0">
              <img
                :src="'data:image/svg+xml;utf8,' + encodeURIComponent(totpSetup.qrSvg)"
                alt="TOTP QR"
                class="w-full h-full"
              />
            </div>
            <div class="space-y-2 min-w-0 flex-1">
              <div class="md-caption">扫码或手动输入密钥：</div>
              <code class="block p-2 rounded-lg bg-md-surface font-mono text-xs break-all">
                {{ totpSetup.secret }}
              </code>
              <div class="flex items-center gap-2">
                <input
                  v-model="totpCode"
                  type="text"
                  inputmode="numeric"
                  maxlength="6"
                  placeholder="6 位验证码"
                  class="md-field md-field-sm w-32 font-mono text-center"
                />
                <button
                  type="button"
                  class="md-btn-filled md-btn-sm"
                  @click="confirmTotpSetup"
                >
                  激活
                </button>
                <button
                  type="button"
                  class="md-btn-text md-btn-sm"
                  @click="totpSetup = null"
                >
                  取消
                </button>
              </div>
            </div>
          </div>

          <div v-if="recoveryCodes.length > 0" class="md-pane-high p-3.5 space-y-2">
            <div class="md-label text-md-primary">一次性恢复码（请立即离线保存）</div>
            <div class="grid grid-cols-2 sm:grid-cols-4 gap-2 font-mono text-xs">
              <code
                v-for="code in recoveryCodes"
                :key="code"
                class="p-1.5 rounded bg-md-surface text-center"
              >
                {{ code }}
              </code>
            </div>
          </div>

          <form
            v-if="totpEnabled && showDisableTotpPrompt"
            class="md-pane-high p-3.5 space-y-3"
            @submit.prevent="disableTotp"
          >
            <div class="md-caption">输入管理员密码或 6 位动态验证码确认停用：</div>
            <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              <MdPasswordField
                v-model="disableTotpPassword"
                size="sm"
                autocomplete="current-password"
                placeholder="管理员密码"
              />
              <input
                v-model="disableTotpCode"
                type="text"
                inputmode="numeric"
                maxlength="6"
                placeholder="或 6 位动态验证码"
                class="md-field md-field-sm font-mono text-center"
              />
            </div>
            <div class="flex items-center justify-end gap-2">
              <button
                type="button"
                class="md-btn-text md-btn-sm"
                :disabled="disablingTotp"
                @click="cancelDisableTotpPrompt"
              >
                取消
              </button>
              <button
                type="submit"
                class="md-btn-danger md-btn-sm"
                :disabled="disablingTotp"
              >
                {{ disablingTotp ? '停用中...' : '确认停用' }}
              </button>
            </div>
          </form>
        </div>
      </div>
    </section>

    <!-- 3. Storage & Cleanup -->
    <section class="space-y-2.5">
      <div class="flex flex-wrap items-center justify-between gap-2 px-1">
        <div class="flex items-center gap-2">
          <h2 class="md-title">存储</h2>
          <span v-if="storage" class="md-caption tabular-nums">
            共 {{ formatBytes(storage.totals.managedBytes) }}
          </span>
        </div>

        <div class="flex items-center gap-1.5">
          <button
            v-if="storage && storage.totals.temporaryBytes > 0"
            type="button"
            class="md-btn-outlined md-btn-sm"
            @click="cleanupConfirm = { scope: 'temporary', category: 'all' }"
          >
            清理临时文件 ({{ formatBytes(storage.totals.temporaryBytes) }})
          </button>
          <button
            type="button"
            class="md-icon-btn md-icon-btn-sm"
            title="刷新存储统计"
            :disabled="loadingStorage"
            @click="loadAuthAndStorage"
          >
            <RefreshCw class="w-4 h-4" :class="loadingStorage ? 'animate-spin' : ''" />
          </button>
        </div>
      </div>

      <div
        v-if="!storage || storage.accounts.length === 0"
        class="md-pane p-6 text-center md-caption"
      >
        暂无实例存储数据
      </div>

      <div v-else class="md-list">
        <div
          v-for="row in storage.accounts"
          :key="row.botId"
          class="md-list-row flex-wrap"
        >
          <div class="min-w-0 space-y-0.5">
            <div class="flex items-center gap-2 min-w-0">
              <span class="md-badge md-badge-tonal shrink-0">
                {{ formatProtocolTag(row.protocol) }}
              </span>
              <span class="md-body font-medium truncate">{{ row.nickname }}</span>
              <span class="md-caption font-mono shrink-0">#{{ row.botId }}</span>
            </div>
            <div class="md-caption tabular-nums">
              {{ row.messageCount }} 条消息 · {{ formatBytes(row.totalBytes) }}（消息 {{ formatBytes(row.messagesBytes) }} · 媒体 {{ formatBytes(row.mediaBytes) }} · 回应 {{ formatBytes(row.reactionsBytes) }}）
            </div>
          </div>

          <div class="flex items-center gap-2 shrink-0">
            <MdSelect
              :model-value="selectedCategory[row.botId] || 'all'"
              :options="cleanupCategoryOptions"
              size="sm"
              class="w-auto min-w-28"
              @update:model-value="(val) => (selectedCategory[row.botId] = val)"
            />
            <button
              type="button"
              class="md-btn-danger md-btn-sm"
              @click="
                cleanupConfirm = {
                  scope: 'account',
                  botId: row.botId,
                  nickname: row.nickname,
                  category: selectedCategory[row.botId] || 'all',
                }
              "
            >
              <Trash2 class="w-3.5 h-3.5" />
              <span>清理</span>
            </button>
          </div>
        </div>
      </div>
    </section>

    <!-- Confirm Storage Cleanup Dialog -->
    <MdDialog
      :open="Boolean(cleanupConfirm)"
      :persistent="cleaningUp"
      class="space-y-4"
      @close="cleanupConfirm = null"
    >
      <template v-if="cleanupConfirm">
        <h3 class="md-title-lg">确认清理存储？</h3>
        <p class="md-body text-md-on-surface-variant">
          <template v-if="cleanupConfirm.scope === 'temporary'">
            即将清空所有上传临时文件，此操作不可撤销。
          </template>
          <template v-else>
            即将清理实例
            <strong class="text-md-on-surface">{{ cleanupConfirm.nickname }} (#{{ cleanupConfirm.botId }})</strong>
            的<strong>{{ categoryLabels[cleanupConfirm.category] }}</strong>，此操作不可撤销。
          </template>
        </p>
        <div class="flex items-center justify-end gap-2">
          <button
            type="button"
            class="md-btn-text"
            :disabled="cleaningUp"
            @click="cleanupConfirm = null"
          >
            取消
          </button>
          <button
            type="button"
            class="md-btn-danger"
            :disabled="cleaningUp"
            @click="executeCleanup"
          >
            {{ cleaningUp ? '清理中...' : '确认清理' }}
          </button>
        </div>
      </template>
    </MdDialog>
  </div>
</template>
