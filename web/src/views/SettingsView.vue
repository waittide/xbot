<script setup lang="ts">
import { onMounted, ref } from 'vue'
import {
  Check,
  Database,
  KeyRound,
  Layers,
  Palette,
  RefreshCw,
  ShieldCheck,
  Trash2,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { PasswordRuleCheck, StorageSnapshot } from '../api/types'
import {
  appStore,
  pushToast,
  refreshAccountsAndConnections,
  refreshAuthState,
  saveAppearance,
} from '../stores/app'

type AccountCleanupCategory = 'all' | 'messages' | 'media' | 'reactions'

const seedPresets = [
  { name: 'Google Blue', hex: '#0b57d0' },
  { name: 'Teal Cyan', hex: '#006a6a' },
  { name: 'Emerald', hex: '#146c2e' },
  { name: 'Iris Violet', hex: '#65558f' },
  { name: 'Coral Rose', hex: '#984061' },
  { name: 'Amber Gold', hex: '#855300' },
]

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

function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB']
  let val = bytes
  let idx = 0
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024
    idx += 1
  }
  return `${val.toFixed(idx === 0 ? 0 : 1)} ${units[idx]}`
}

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
      refreshAccountsAndConnections(),
    ])
    if (authRes) {
      totpEnabled.value = authRes.totpEnabled
    }
    storage.value = storeRes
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
    pushToast('TOTP 双因素认证已启用，请妥善保存恢复码', 'success')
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
    pushToast('请输入当前管理员密码或 6 位动态验证码以确认停用', 'error')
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
    pushToast('已关闭 TOTP 双因素认证', 'info')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '关闭 TOTP 失败', 'error')
  } finally {
    disablingTotp.value = false
  }
}

async function cleanupStorage(
  scope: 'logs' | 'temporary' | 'account',
  botId?: string,
  category: AccountCleanupCategory = 'all',
) {
  try {
    await apiFetch('/api/system/storage/cleanup', {
      method: 'POST',
      body: JSON.stringify({
        scope,
        botId,
        category: scope === 'account' ? category : undefined,
      }),
    })
    await loadAuthAndStorage()
    pushToast('存储清理已完成', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '清理失败', 'error')
  }
}

onMounted(async () => {
  await loadAuthAndStorage()
})
</script>

<template>
  <div class="space-y-6">
    <!-- 1. Material You Dynamic Appearance Studio -->
    <section class="md-card-outlined p-6 space-y-5">
      <div class="flex items-center gap-2.5">
        <Palette class="w-5 h-5 text-md-primary" />
        <div>
          <h2 class="md-title-large">Material You 动态色彩工作室</h2>
          <p class="md-body-small text-md-on-surface-variant">
            基于 OKLCH 色彩空间实时推导 Google Material Design 3 全套明暗色调表面
          </p>
        </div>
      </div>

      <div class="flex flex-wrap items-center justify-between gap-4">
        <div class="space-y-1.5">
          <div class="md-label-medium text-md-on-surface-variant">主题明暗模式</div>
          <div class="md-segmented">
            <button
              type="button"
              class="md-segmented-item"
              :class="appStore.appearance.mode === 'system' ? 'md-segmented-active' : ''"
              @click="saveAppearance({ mode: 'system' })"
            >
              跟随系统
            </button>
            <button
              type="button"
              class="md-segmented-item"
              :class="appStore.appearance.mode === 'light' ? 'md-segmented-active' : ''"
              @click="saveAppearance({ mode: 'light' })"
            >
              浅色 Light
            </button>
            <button
              type="button"
              class="md-segmented-item"
              :class="appStore.appearance.mode === 'dark' ? 'md-segmented-active' : ''"
              @click="saveAppearance({ mode: 'dark' })"
            >
              深色 Dark
            </button>
          </div>
        </div>

        <div class="space-y-1.5">
          <div class="md-label-medium text-md-on-surface-variant">主色种子 (Seed Color)</div>
          <div class="flex flex-wrap items-center gap-2.5">
            <button
              v-for="preset in seedPresets"
              :key="preset.hex"
              type="button"
              class="w-9 h-9 rounded-full flex items-center justify-center border-2 transition cursor-pointer"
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
                class="w-4 h-4 text-white"
              />
            </button>
            <input
              :value="appStore.appearance.accent"
              type="color"
              class="w-9 h-9 rounded-full cursor-pointer border border-md-outline bg-transparent p-0.5"
              title="自定义种子色"
              @change="saveAppearance({ accent: ($event.target as HTMLInputElement).value })"
            />
          </div>
        </div>
      </div>

      <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <label class="flex items-center justify-between gap-3 p-3.5 rounded-2xl bg-md-surface-container">
          <div>
            <div class="md-title-small">OLED 纯黑深色背景</div>
            <div class="md-body-small text-md-on-surface-variant">
              深色模式下将底层 Surface 设为纯黑 #000000
            </div>
          </div>
          <input
            :checked="appStore.appearance.pureBlack"
            type="checkbox"
            class="md-switch"
            @change="saveAppearance({ pureBlack: ($event.target as HTMLInputElement).checked })"
          />
        </label>

        <label class="flex items-center justify-between gap-3 p-3.5 rounded-2xl bg-md-surface-container">
          <div>
            <div class="md-title-small">固定展开左侧导航抽屉</div>
            <div class="md-body-small text-md-on-surface-variant">
              关闭时使用紧凑 80px MD3 Navigation Rail
            </div>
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

    <!-- 2. DDD Hexagonal Architecture & Southbound Protocol Registry -->
    <section class="md-card-outlined p-6 space-y-4">
      <div class="flex items-center gap-2.5">
        <Layers class="w-5 h-5 text-md-primary" />
        <div>
          <h2 class="md-title-large">DDD 分层架构与南向协议注册表</h2>
          <p class="md-body-small text-md-on-surface-variant">
            北向固定暴露标准 OneBot v11 接口，南向通过 <code class="font-mono">xbot-domain</code> 端口隔离具体 IM 协议
          </p>
        </div>
      </div>

      <div class="grid grid-cols-1 md:grid-cols-2 gap-3">
        <div
          v-for="proto in appStore.protocols"
          :key="proto.id"
          class="md-card-tonal p-4 space-y-1.5"
        >
          <div class="flex items-center justify-between">
            <span class="md-title-small">{{ proto.displayName }} (<code class="font-mono">{{ proto.id }}</code>)</span>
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
          <p class="md-body-small text-md-on-surface-variant">{{ proto.summary }}</p>
        </div>
      </div>
    </section>

    <!-- 3. Security: Password & TOTP 2FA -->
    <section class="grid grid-cols-1 lg:grid-cols-2 gap-5">
      <form class="md-card-outlined p-6 space-y-4" @submit.prevent="submitPasswordChange">
        <div class="flex items-center gap-2.5">
          <KeyRound class="w-5 h-5 text-md-primary" />
          <h2 class="md-title-large">修改管理员密码</h2>
        </div>

        <div class="space-y-3">
          <div class="space-y-1">
            <label class="md-label-medium text-md-on-surface-variant">当前密码</label>
            <input v-model="oldPassword" type="password" class="md-input" />
          </div>
          <div class="space-y-1">
            <label class="md-label-medium text-md-on-surface-variant">新密码（至少 10 位）</label>
            <input
              v-model="newPassword"
              type="password"
              class="md-input"
              @input="checkStrength"
            />
          </div>
        </div>

        <div v-if="strengthRules.length > 0" class="flex flex-wrap gap-2">
          <span
            v-for="r in strengthRules"
            :key="r.id"
            class="px-2.5 py-0.5 rounded-full md-label-small"
            :class="
              r.passed
                ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                : 'bg-md-surface-container-highest text-md-on-surface-variant'
            "
          >
            {{ r.passed ? '✓' : '·' }} {{ r.label }}
          </span>
        </div>

        <div class="flex justify-end">
          <button
            type="submit"
            class="md-btn-filled"
            :disabled="changingPwd || !strengthValid"
          >
            {{ changingPwd ? '更新中...' : '保存新密码' }}
          </button>
        </div>
      </form>

      <div class="md-card-outlined p-6 space-y-4">
        <div class="flex items-center justify-between">
          <div class="flex items-center gap-2.5">
            <ShieldCheck class="w-5 h-5 text-md-primary" />
            <h2 class="md-title-large">TOTP 双因素认证 (2FA)</h2>
          </div>
          <span
            class="px-2.5 py-0.5 rounded-full md-label-small"
            :class="
              totpEnabled
                ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                : 'bg-md-surface-container-highest text-md-on-surface-variant'
            "
          >
            {{ totpEnabled ? '已启用' : '未启用' }}
          </span>
        </div>

        <p class="md-body-small text-md-on-surface-variant">
          兼容 Google Authenticator、1Password、Bitwarden 等标准 RFC 6238 动态口令应用。
        </p>

        <div v-if="!totpEnabled && !totpSetup">
          <button type="button" class="md-btn-tonal" @click="beginTotpSetup">
            配置双因素验证器
          </button>
        </div>

        <div v-if="totpSetup" class="space-y-3">
          <div class="flex flex-col sm:flex-row items-center gap-4 p-3 rounded-2xl bg-md-surface-container">
            <div class="w-36 h-36 bg-white p-2 rounded-xl shrink-0">
              <img
                :src="'data:image/svg+xml;utf8,' + encodeURIComponent(totpSetup.qrSvg)"
                alt="TOTP QR"
                class="w-full h-full"
              />
            </div>
            <div class="space-y-2 min-w-0">
              <div class="md-body-small text-md-on-surface-variant">
                扫描二维码或手动输入密钥：
              </div>
              <code class="block p-2 rounded-lg bg-md-surface font-mono text-xs break-all">
                {{ totpSetup.secret }}
              </code>
              <div class="flex items-center gap-2">
                <input
                  v-model="totpCode"
                  type="text"
                  maxlength="6"
                  placeholder="6 位验证码"
                  class="md-input !w-36 font-mono text-center"
                />
                <button type="button" class="md-btn-filled" @click="confirmTotpSetup">
                  激活
                </button>
              </div>
            </div>
          </div>
        </div>

        <div v-if="recoveryCodes.length > 0" class="md-card-tonal p-4 space-y-2">
          <div class="md-label-large text-md-primary">一次性恢复码（请立即离线备份）</div>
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

        <div v-if="totpEnabled" class="space-y-3">
          <button
            v-if="!showDisableTotpPrompt"
            type="button"
            class="md-btn-error-tonal"
            @click="showDisableTotpPrompt = true"
          >
            停用双因素认证
          </button>

          <form
            v-else
            class="p-4 rounded-2xl bg-md-surface-container space-y-3"
            @submit.prevent="disableTotp"
          >
            <div class="md-body-small text-md-on-surface-variant">
              请输入当前管理员密码或 6 位动态验证码以确认停用双因素认证：
            </div>
            <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              <input
                v-model="disableTotpPassword"
                type="password"
                autocomplete="current-password"
                placeholder="当前管理员密码"
                class="md-input"
              />
              <input
                v-model="disableTotpCode"
                type="text"
                inputmode="numeric"
                maxlength="6"
                placeholder="或 6 位 TOTP 验证码"
                class="md-input font-mono text-center"
              />
            </div>
            <div class="flex items-center justify-end gap-2">
              <button
                type="button"
                class="md-btn-text !h-9"
                :disabled="disablingTotp"
                @click="cancelDisableTotpPrompt"
              >
                取消
              </button>
              <button
                type="submit"
                class="md-btn-error-tonal !h-9"
                :disabled="disablingTotp"
              >
                {{ disablingTotp ? '停用中...' : '确认停用' }}
              </button>
            </div>
          </form>
        </div>
      </div>
    </section>

    <!-- 4. SQLite Storage & Cleanup -->
    <section class="md-card-outlined p-6 space-y-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex items-center gap-2.5">
          <Database class="w-5 h-5 text-md-primary" />
          <div>
            <h2 class="md-title-large">SQLite 消息仓库与缓存清理</h2>
            <p class="md-body-small text-md-on-surface-variant">
              总托管占用 {{ storage ? formatBytes(storage.totals.managedBytes) : '--' }}
            </p>
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            class="md-btn-outlined !h-9 !px-3.5"
            @click="cleanupStorage('temporary')"
          >
            清理上传临时文件 ({{ storage ? formatBytes(storage.totals.temporaryBytes) : '0 B' }})
          </button>
          <button
            type="button"
            class="md-icon-btn"
            :disabled="loadingStorage"
            @click="loadAuthAndStorage"
          >
            <RefreshCw class="w-4 h-4" :class="loadingStorage ? 'animate-spin' : ''" />
          </button>
        </div>
      </div>

      <div
        v-if="storage && storage.accounts.length > 0"
        class="grid grid-cols-1 md:grid-cols-2 gap-3"
      >
        <div
          v-for="row in storage.accounts"
          :key="row.botId"
          class="p-4 rounded-2xl bg-md-surface-container-low space-y-3"
        >
          <div>
            <div class="md-title-small">
              {{ row.nickname }} (#{{ row.botId }} · {{ row.protocol }})
            </div>
            <div class="md-body-small text-md-on-surface-variant tabular-nums">
              已索引 {{ row.messageCount }} 条消息 · 总占用 {{ formatBytes(row.totalBytes) }}
            </div>
            <div class="md-body-small text-md-on-surface-variant tabular-nums">
              消息 {{ formatBytes(row.messagesBytes) }} · 媒体 {{ formatBytes(row.mediaBytes) }} · 回应 {{ formatBytes(row.reactionsBytes) }}
            </div>
          </div>

          <div class="flex flex-wrap items-center justify-end gap-1.5">
            <button
              type="button"
              class="md-chip !h-8 !px-2.5 !text-xs"
              @click="cleanupStorage('account', row.botId, 'messages')"
            >
              清理消息
            </button>
            <button
              type="button"
              class="md-chip !h-8 !px-2.5 !text-xs"
              @click="cleanupStorage('account', row.botId, 'media')"
            >
              清理媒体
            </button>
            <button
              type="button"
              class="md-chip !h-8 !px-2.5 !text-xs"
              @click="cleanupStorage('account', row.botId, 'reactions')"
            >
              清理回应
            </button>
            <button
              type="button"
              class="md-btn-error-tonal !h-8 !px-3"
              @click="cleanupStorage('account', row.botId, 'all')"
            >
              <Trash2 class="w-3.5 h-3.5" />
              <span>清空全部</span>
            </button>
          </div>
        </div>
      </div>
    </section>
  </div>
</template>
