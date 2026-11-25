<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { Palette, ShieldCheck, Globe, Database, Info, Trash2, Check } from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { StorageSnapshot } from '../api/types'
import { appStore, pushToast, saveAppearance } from '../stores/app'

const activeSection = ref<'appearance' | 'security' | 'gateway' | 'storage' | 'about'>(
  'appearance',
)

const md3Seeds = [
  { name: 'Google 蓝 (Default)', hex: '#0b57d0' },
  { name: 'Material 基准紫', hex: '#6750a4' },
  { name: '青碧绿 (Teal)', hex: '#006a6a' },
  { name: '森林绿 (Green)', hex: '#146c2e' },
  { name: '朱砂红 (Red)', hex: '#b3261e' },
  { name: '琥珀金 (Amber)', hex: '#7d5700' },
  { name: '靛青蓝 (Indigo)', hex: '#4355b9' },
  { name: '雪琉紫 (Lavender)', hex: '#8561bd' },
]

// Security state
const oldPassword = ref('')
const newPassword = ref('')
const pwdRules = ref<Array<{ id: string; label: string; passed: boolean }>>([])
const totpEnabled = ref(false)
const totpSetupSvg = ref('')
const totpSecret = ref('')
const totpConfirmCode = ref('')
const recoveryCodes = ref<string[]>([])

// Gateway state
const signUrl = ref('https://sign.lagrangecore.org/api/sign/46494')
const musicSignUrl = ref('')
const videoUploadConcurrency = ref(2)

// Storage state
const storage = ref<StorageSnapshot | null>(null)

function formatBytes(bytes: number): string {
  if (bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB']
  let i = 0
  let v = bytes
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024
    i++
  }
  return `${v.toFixed(i > 0 ? 1 : 0)} ${units[i]}`
}

async function checkStrengthLive() {
  try {
    const res = await apiFetch<{
      valid: boolean
      rules: Array<{ id: string; label: string; passed: boolean }>
    }>('/api/auth/check-strength', {
      method: 'POST',
      body: JSON.stringify({ password: newPassword.value }),
    })
    pwdRules.value = res.rules || []
  } catch {
    // ignore
  }
}

async function submitPasswordChange() {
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
    pwdRules.value = []
    pushToast('管理员密码已更新，其余历史会话已吊销', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '修改密码失败', 'error')
  }
}

async function beginTotp() {
  try {
    const res = await apiFetch<{ secret: string; qrSvg: string }>(
      '/api/auth/totp/begin',
      { method: 'POST' },
    )
    totpSecret.value = res.secret
    totpSetupSvg.value = res.qrSvg
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '开启失败', 'error')
  }
}

async function confirmTotp() {
  try {
    const res = await apiFetch<{ recoveryCodes: string[] }>(
      '/api/auth/totp/confirm',
      {
        method: 'POST',
        body: JSON.stringify({ code: totpConfirmCode.value }),
      },
    )
    totpEnabled.value = true
    totpSetupSvg.value = ''
    recoveryCodes.value = res.recoveryCodes || []
    pushToast('TOTP 双因素认证已启用，请妥善保存恢复码', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '验证失败', 'error')
  }
}

async function disableTotp() {
  await apiFetch('/api/auth/totp/disable', { method: 'POST' })
  totpEnabled.value = false
  recoveryCodes.value = []
  pushToast('已关闭双因素认证', 'info')
}

async function saveGateway() {
  try {
    await apiFetch('/api/global-config', {
      method: 'POST',
      body: JSON.stringify({
        signUrl: signUrl.value,
        musicSignUrl: musicSignUrl.value,
        videoUploadConcurrency: videoUploadConcurrency.value,
      }),
    })
    pushToast('全局协议签名网关已保存并同步至账号管理器', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '保存失败', 'error')
  }
}

async function loadStorage() {
  try {
    storage.value = await apiFetch<StorageSnapshot>('/api/system/storage')
  } catch {
    // ignore
  }
}

async function cleanupStorage(scope: string, uin?: string, category?: string) {
  try {
    await apiFetch('/api/system/storage/cleanup', {
      method: 'POST',
      body: JSON.stringify({ scope, uin, category }),
    })
    await loadStorage()
    pushToast('存储空间清理完成', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '清理失败', 'error')
  }
}

onMounted(async () => {
  try {
    const [authState, gw] = await Promise.all([
      apiFetch<{ totpEnabled: boolean }>('/api/auth/state'),
      apiFetch<{
        config: {
          signUrl: string
          musicSignUrl: string
          videoUploadConcurrency: number
        }
      }>('/api/global-config'),
    ])
    totpEnabled.value = Boolean(authState.totpEnabled)
    if (gw.config) {
      signUrl.value = gw.config.signUrl
      musicSignUrl.value = gw.config.musicSignUrl
      videoUploadConcurrency.value = gw.config.videoUploadConcurrency
    }
  } catch {
    // ignore
  }
  void loadStorage()
})
</script>

<template>
  <div class="max-w-6xl mx-auto grid grid-cols-1 md:grid-cols-12 gap-5">
    <!-- Left MD3 Navigation Destinations -->
    <div class="md:col-span-3 space-y-1">
      <button
        v-for="item in [
          { id: 'appearance', label: 'Material You 外观', icon: Palette },
          { id: 'security', label: '账号与安全', icon: ShieldCheck },
          { id: 'gateway', label: '协议签名网关', icon: Globe },
          { id: 'storage', label: '存储与数据清理', icon: Database },
          { id: 'about', label: '关于项目', icon: Info },
        ] as const"
        :key="item.id"
        type="button"
        class="w-full h-12 px-4 rounded-full flex items-center gap-3 md-label-large transition cursor-pointer"
        :class="
          activeSection === item.id
            ? 'bg-md-secondary-container text-md-on-secondary-container'
            : 'text-md-on-surface-variant hover:bg-md-on-surface/6 hover:text-md-on-surface'
        "
        @click="activeSection = item.id"
      >
        <component :is="item.icon" class="w-5 h-5" />
        <span>{{ item.label }}</span>
      </button>
    </div>

    <!-- Right MD3 Content Cards -->
    <div class="md:col-span-9 space-y-5">
      <!-- Material You Dynamic Color Studio -->
      <div v-if="activeSection === 'appearance'" class="md-card-elevated p-6 space-y-6">
        <div>
          <h2 class="md-title-large">Material Design 3 动态色彩（Material You）</h2>
          <p class="md-body-medium text-md-on-surface-variant mt-1">
            从任意种子色自动派生 Primary、Secondary、Tertiary 与 5 级 Surface Container 色调体系
          </p>
        </div>

        <!-- Mode Segmented Button -->
        <div class="space-y-2">
          <div class="md-label-large text-md-on-surface-variant">色彩模式</div>
          <div class="md-segmented w-full sm:w-auto">
            <button
              v-for="m in [
                { id: 'system', label: '跟随系统' },
                { id: 'light', label: '浅色模式' },
                { id: 'dark', label: '深色模式' },
              ] as const"
              :key="m.id"
              type="button"
              class="md-segmented-item flex-1 sm:flex-initial !px-5"
              :class="appStore.appearance.mode === m.id ? 'md-segmented-active' : ''"
              @click="saveAppearance({ mode: m.id })"
            >
              <Check v-if="appStore.appearance.mode === m.id" class="w-4 h-4" />
              <span>{{ m.label }}</span>
            </button>
          </div>
        </div>

        <!-- Seed Color Swatches -->
        <div class="space-y-2.5">
          <div class="md-label-large text-md-on-surface-variant">动态主题种子色 (Seed Color)</div>
          <div class="flex flex-wrap items-center gap-2.5">
            <button
              v-for="sw in md3Seeds"
              :key="sw.hex"
              type="button"
              class="md-chip !h-9 !px-3.5"
              :class="
                appStore.appearance.accent.toLowerCase() === sw.hex
                  ? 'md-chip-selected'
                  : ''
              "
              @click="saveAppearance({ accent: sw.hex })"
            >
              <span
                class="w-4 h-4 rounded-full border border-black/10"
                :style="{ backgroundColor: sw.hex }"
              />
              <span>{{ sw.name }}</span>
            </button>

            <label
              class="md-chip !h-9 !px-3 cursor-pointer"
              title="自定义任意种子色"
            >
              <input
                :value="appStore.appearance.accent"
                type="color"
                class="w-5 h-5 rounded cursor-pointer border-0 bg-transparent"
                @input="
                  saveAppearance({ accent: ($event.target as HTMLInputElement).value })
                "
              />
              <span>自定义取色</span>
            </label>
          </div>
        </div>

        <!-- Live Tonal Role Preview Strip -->
        <div class="grid grid-cols-2 sm:grid-cols-4 gap-2.5 pt-1">
          <div class="p-3 rounded-2xl bg-md-primary text-md-on-primary md-label-medium">
            Primary
          </div>
          <div class="p-3 rounded-2xl bg-md-primary-container text-md-on-primary-container md-label-medium">
            Primary Container
          </div>
          <div class="p-3 rounded-2xl bg-md-secondary-container text-md-on-secondary-container md-label-medium">
            Secondary Container
          </div>
          <div class="p-3 rounded-2xl bg-md-tertiary-container text-md-on-tertiary-container md-label-medium">
            Tertiary Container
          </div>
        </div>

        <!-- MD3 Switches -->
        <div class="space-y-4 pt-4 border-t border-md-outline-variant/60">
          <label class="flex items-center justify-between gap-4 cursor-pointer">
            <div>
              <div class="md-title-small">OLED 纯黑深色背景</div>
              <div class="md-body-small text-md-on-surface-variant">
                深色模式下将底层 Surface 设为纯黑 `#000000`
              </div>
            </div>
            <input
              :checked="appStore.appearance.pureBlack"
              type="checkbox"
              class="md-switch"
              @change="
                saveAppearance({ pureBlack: ($event.target as HTMLInputElement).checked })
              "
            />
          </label>

          <label class="flex items-center justify-between gap-4 cursor-pointer">
            <div>
              <div class="md-title-small">展开标准导航抽屉 (Navigation Drawer)</div>
              <div class="md-body-small text-md-on-surface-variant">
                关闭时桌面端默认显示紧凑型 MD3 Navigation Rail
              </div>
            </div>
            <input
              :checked="appStore.appearance.sidebarPinned"
              type="checkbox"
              class="md-switch"
              @change="
                saveAppearance({
                  sidebarPinned: ($event.target as HTMLInputElement).checked,
                })
              "
            />
          </label>
        </div>
      </div>

      <!-- Security -->
      <div v-if="activeSection === 'security'" class="space-y-5">
        <div class="md-card-elevated p-6 space-y-4">
          <h2 class="md-title-large">修改管理员密码</h2>
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <label class="space-y-1">
              <span class="md-label-medium text-md-on-surface-variant">当前旧密码</span>
              <input v-model="oldPassword" type="password" class="md-input" />
            </label>
            <label class="space-y-1">
              <span class="md-label-medium text-md-on-surface-variant">
                新密码（至少 10 位）
              </span>
              <input
                v-model="newPassword"
                type="password"
                class="md-input"
                @input="checkStrengthLive"
              />
            </label>
          </div>

          <div v-if="pwdRules.length > 0" class="flex flex-wrap gap-2">
            <span
              v-for="r in pwdRules"
              :key="r.id"
              class="px-3 py-1 rounded-full md-label-small"
              :class="
                r.passed
                  ? 'bg-md-primary-container text-md-on-primary-container'
                  : 'bg-md-surface-container-high text-md-on-surface-variant'
              "
            >
              {{ r.passed ? '✓' : '○' }} {{ r.label }}
            </span>
          </div>

          <button type="button" class="md-btn-filled" @click="submitPasswordChange">
            更新密码并吊销其他会话
          </button>
        </div>

        <div class="md-card-elevated p-6 space-y-4">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h3 class="md-title-medium">TOTP 双因素认证 (2FA)</h3>
              <p class="md-body-small text-md-on-surface-variant mt-0.5">
                通过 Google Authenticator 等验证器提供 30 秒动态口令保护
              </p>
            </div>
            <button
              v-if="!totpEnabled && !totpSetupSvg"
              type="button"
              class="md-btn-tonal"
              @click="beginTotp"
            >
              开始绑定 2FA
            </button>
            <button
              v-else-if="totpEnabled"
              type="button"
              class="md-btn-error-tonal"
              @click="disableTotp"
            >
              关闭 2FA
            </button>
          </div>

          <div
            v-if="totpSetupSvg"
            class="p-5 rounded-3xl bg-md-surface-container space-y-3"
          >
            <div
              class="w-40 h-40 bg-white p-2.5 rounded-2xl mx-auto [&>svg]:w-full [&>svg]:h-full"
              v-html="totpSetupSvg"
            />
            <div class="text-center font-mono md-body-small text-md-on-surface-variant">
              密钥: {{ totpSecret }}
            </div>
            <div class="flex items-center gap-2.5 max-w-xs mx-auto">
              <input
                v-model="totpConfirmCode"
                type="text"
                maxlength="6"
                placeholder="输入 6 位验证码"
                class="md-input font-mono text-center"
              />
              <button type="button" class="md-btn-filled shrink-0" @click="confirmTotp">
                激活
              </button>
            </div>
          </div>

          <div
            v-if="recoveryCodes.length > 0"
            class="p-4 rounded-2xl bg-md-tertiary-container text-md-on-tertiary-container space-y-2.5"
          >
            <div class="md-title-small">请妥善保存以下一次性恢复码：</div>
            <div class="grid grid-cols-2 sm:grid-cols-4 gap-2 font-mono md-body-small">
              <span
                v-for="c in recoveryCodes"
                :key="c"
                class="px-2.5 py-1.5 rounded-xl bg-md-surface-container-lowest text-md-on-surface text-center"
              >
                {{ c }}
              </span>
            </div>
          </div>
        </div>
      </div>

      <!-- Gateway -->
      <div v-if="activeSection === 'gateway'" class="md-card-elevated p-6 space-y-5">
        <div>
          <h2 class="md-title-large">NTQQ 签名与媒体网关</h2>
          <p class="md-body-medium text-md-on-surface-variant mt-1">
            配置 Lagrange 兼容 SSO 请求签名服务地址与 BDH Highway 上传并发度
          </p>
        </div>

        <label class="block space-y-1.5">
          <span class="md-label-medium text-md-on-surface-variant">
            Linux NTQQ Sign Provider URL
          </span>
          <input v-model="signUrl" type="text" class="md-input font-mono" />
        </label>

        <label class="block space-y-1.5">
          <span class="md-label-medium text-md-on-surface-variant">
            音乐卡片签名地址（可选）
          </span>
          <input
            v-model="musicSignUrl"
            type="text"
            placeholder="留空使用内置卡片构造"
            class="md-input font-mono"
          />
        </label>

        <label class="block space-y-1.5">
          <span class="md-label-medium text-md-on-surface-variant">
            BDH Highway 多媒体并发数
          </span>
          <input
            v-model.number="videoUploadConcurrency"
            type="number"
            min="1"
            max="8"
            class="md-input !w-36 font-mono tabular-nums"
          />
        </label>

        <button type="button" class="md-btn-filled" @click="saveGateway">
          保存并同步网关配置
        </button>
      </div>

      <!-- Storage -->
      <div v-if="activeSection === 'storage'" class="md-card-elevated p-6 space-y-5">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 class="md-title-large">SQLite 存储与临时文件管理</h2>
            <p class="md-body-medium text-md-on-surface-variant mt-0.5">
              当前托管总空间：{{ storage ? formatBytes(storage.totals.managedBytes) : '--' }}
            </p>
          </div>
          <div class="flex flex-wrap gap-2">
            <button
              type="button"
              class="md-btn-tonal !h-9"
              @click="cleanupStorage('temporary')"
            >
              清理临时上传 ({{ storage ? formatBytes(storage.totals.temporaryBytes) : '0 B' }})
            </button>
            <button
              type="button"
              class="md-btn-outlined !h-9"
              @click="cleanupStorage('logs')"
            >
              清空内存日志
            </button>
          </div>
        </div>

        <div class="space-y-3">
          <div
            v-for="row in storage?.accounts || []"
            :key="row.uin"
            class="p-4 rounded-2xl bg-md-surface-container flex flex-wrap items-center justify-between gap-3"
          >
            <div>
              <div class="md-title-small">
                {{ row.nickname }}
                <span class="font-mono text-md-on-surface-variant font-normal">
                  ({{ row.uin }})
                </span>
              </div>
              <div class="md-body-small text-md-on-surface-variant tabular-nums mt-0.5">
                消息 {{ row.messageCount }} 条 ({{ formatBytes(row.messagesBytes) }}) · 媒体索引
                {{ formatBytes(row.mediaBytes) }}
              </div>
            </div>
            <button
              type="button"
              class="md-btn-error-tonal"
              @click="cleanupStorage('account', row.uin, 'messages')"
            >
              <Trash2 class="w-4 h-4" />
              <span>清空消息表</span>
            </button>
          </div>
        </div>
      </div>

      <!-- About -->
      <div v-if="activeSection === 'about'" class="md-card-elevated p-6 space-y-4">
        <h2 class="md-title-large">关于 ntqq_protocol_rs</h2>
        <p class="md-body-medium text-md-on-surface-variant leading-relaxed">
          本项目采用纯 Rust 异步架构实现 NTQQ 协议引擎与 OneBot v11 标准接入网关，并配备遵循
          <strong>Google Material Design 3（Material You）</strong> 规范的 Vue 3 Web 管理控制台。
        </p>
        <ul class="list-disc pl-5 space-y-2 md-body-medium text-md-on-surface-variant leading-relaxed">
          <li>
            <strong>NTQQ 协议层（参照 Lagrange.Core v2）</strong>：完整实现 TEA、Secp192K1/Prime256V1 ECDH、AES-GCM、WtLogin 扫码/快速重连、OIDB 业务服务与 NTV2 RichMedia Highway 多媒体上传下载。
          </li>
          <li>
            <strong>OneBot v11 网关（参照 SnowLuma）</strong>：支持有符号 32 位确定性消息 ID、CQ 码双向解析、SQLite WAL 存储、HTTP/SSE/Webhook/正反向 WS 热重载适配器与四合一调试台。
          </li>
          <li>
            <strong>Google Material Design 3 界面体系</strong>：动态 OKLCH 种子色调生成、5 级 Surface Container 容器层级、Navigation Rail / Drawer / Bottom Bar 自适应导航与原生 MD3 控件细节。
          </li>
        </ul>
      </div>
    </div>
  </div>
</template>
