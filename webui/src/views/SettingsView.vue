<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { Palette, ShieldCheck, Globe, Database, Info, Trash2 } from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { StorageSnapshot } from '../api/types'
import { appStore, pushToast, saveAppearance } from '../stores/app'

const activeSection = ref<'appearance' | 'security' | 'gateway' | 'storage' | 'about'>(
  'appearance',
)

const accentPresets = [
  { name: '雪琉紫 (SnowLuma)', hex: '#8561bd' },
  { name: '晴空蓝 (Sky)', hex: '#0ea5e9' },
  { name: '海蔚蓝 (Blue)', hex: '#3b82f6' },
  { name: '鸢尾紫 (Violet)', hex: '#8b5cf6' },
  { name: '蔷薇红 (Rose)', hex: '#f43f5e' },
  { name: '翡翠绿 (Emerald)', hex: '#10b981' },
  { name: '琥珀金 (Amber)', hex: '#f59e0b' },
  { name: '暖阳橙 (Orange)', hex: '#f97316' },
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
    pushToast('管理员密码已更新', 'success')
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
    pushToast('TOTP 双因素认证已启用！请妥善保存恢复码', 'success')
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
    pushToast('全局协议网关设置已保存', 'success')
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
    pushToast('清理完成', 'success')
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
    <!-- Left Settings Rail -->
    <div class="md:col-span-3 space-y-1">
      <button
        v-for="item in [
          { id: 'appearance', label: '外观与主题', icon: Palette },
          { id: 'security', label: '账号与安全', icon: ShieldCheck },
          { id: 'gateway', label: '协议与签名网关', icon: Globe },
          { id: 'storage', label: '存储与数据清理', icon: Database },
          { id: 'about', label: '关于项目', icon: Info },
        ] as const"
        :key="item.id"
        type="button"
        class="w-full flex items-center gap-2.5 px-3.5 py-2.5 rounded-xl text-xs font-medium transition cursor-pointer"
        :class="
          activeSection === item.id
            ? 'bg-primary text-primary-fg shadow-xs'
            : 'text-muted-fg hover:text-foreground hover:bg-card'
        "
        @click="activeSection = item.id"
      >
        <component :is="item.icon" class="w-4 h-4" />
        <span>{{ item.label }}</span>
      </button>
    </div>

    <!-- Right Content Pane -->
    <div class="md:col-span-9 space-y-4">
      <!-- Appearance -->
      <div v-if="activeSection === 'appearance'" class="card-elevated p-6 space-y-5">
        <div>
          <h2 class="text-base font-semibold">外观与雪琉主题</h2>
          <p class="text-xs text-muted-fg">自定义明暗模式、主题强调色及环境色混合效果</p>
        </div>

        <div class="space-y-2">
          <div class="text-xs font-medium">色彩模式</div>
          <div class="grid grid-cols-3 gap-2.5">
            <button
              v-for="m in [
                { id: 'system', label: '跟随系统' },
                { id: 'light', label: '浅色模式' },
                { id: 'dark', label: '深色模式' },
              ] as const"
              :key="m.id"
              type="button"
              class="py-2.5 rounded-xl text-xs font-medium border transition cursor-pointer"
              :class="
                appStore.appearance.mode === m.id
                  ? 'border-primary bg-accent text-primary font-semibold'
                  : 'border-border bg-muted/50 text-muted-fg'
              "
              @click="saveAppearance({ mode: m.id })"
            >
              {{ m.label }}
            </button>
          </div>
        </div>

        <div class="space-y-2">
          <div class="text-xs font-medium">主题强调色</div>
          <div class="flex flex-wrap items-center gap-2.5">
            <button
              v-for="sw in accentPresets"
              :key="sw.hex"
              type="button"
              class="inline-flex items-center gap-2 px-3 py-1.5 rounded-xl text-xs border transition cursor-pointer"
              :class="
                appStore.appearance.accent.toLowerCase() === sw.hex
                  ? 'border-primary bg-accent font-semibold'
                  : 'border-border bg-muted/40'
              "
              @click="saveAppearance({ accent: sw.hex })"
            >
              <span class="w-3.5 h-3.5 rounded-full" :style="{ backgroundColor: sw.hex }" />
              <span>{{ sw.name }}</span>
            </button>
            <input
              :value="appStore.appearance.accent"
              type="color"
              class="w-8 h-8 rounded-lg cursor-pointer border border-border bg-transparent"
              @input="saveAppearance({ accent: ($event.target as HTMLInputElement).value })"
            />
          </div>
        </div>

        <div class="space-y-2.5 pt-2 border-t border-border/60 text-xs">
          <label class="flex items-center justify-between cursor-pointer">
            <span>OLED 纯黑深色背景</span>
            <input
              :checked="appStore.appearance.pureBlack"
              type="checkbox"
              class="accent-primary w-4 h-4"
              @change="saveAppearance({ pureBlack: ($event.target as HTMLInputElement).checked })"
            />
          </label>
          <label class="flex items-center justify-between cursor-pointer">
            <span>固定展开左侧导航栏</span>
            <input
              :checked="appStore.appearance.sidebarPinned"
              type="checkbox"
              class="accent-primary w-4 h-4"
              @change="saveAppearance({ sidebarPinned: ($event.target as HTMLInputElement).checked })"
            />
          </label>
        </div>
      </div>

      <!-- Security -->
      <div v-if="activeSection === 'security'" class="space-y-4">
        <div class="card-elevated p-6 space-y-4">
          <h2 class="text-base font-semibold">修改管理员密码</h2>
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
            <label class="space-y-1">
              <span class="text-muted-fg">当前旧密码</span>
              <input
                v-model="oldPassword"
                type="password"
                class="w-full px-3 py-2 rounded-xl bg-muted/60 border border-border"
              />
            </label>
            <label class="space-y-1">
              <span class="text-muted-fg">新密码 (至少 10 位)</span>
              <input
                v-model="newPassword"
                type="password"
                class="w-full px-3 py-2 rounded-xl bg-muted/60 border border-border"
                @input="checkStrengthLive"
              />
            </label>
          </div>

          <div v-if="pwdRules.length > 0" class="flex flex-wrap gap-2 text-[11px]">
            <span
              v-for="r in pwdRules"
              :key="r.id"
              class="px-2 py-0.5 rounded-md"
              :class="
                r.passed
                  ? 'bg-emerald-500/15 text-emerald-600 dark:text-emerald-300'
                  : 'bg-muted text-muted-fg'
              "
            >
              {{ r.passed ? '✓' : '○' }} {{ r.label }}
            </span>
          </div>

          <button
            type="button"
            class="px-4 py-2 rounded-xl text-xs font-semibold bg-primary text-primary-fg cursor-pointer"
            @click="submitPasswordChange"
          >
            更新密码并吊销其他会话
          </button>
        </div>

        <div class="card-elevated p-6 space-y-4">
          <div class="flex items-center justify-between">
            <div>
              <h3 class="text-sm font-semibold">TOTP 双因素认证 (2FA)</h3>
              <p class="text-xs text-muted-fg">使用验证器 App 提供每 30 秒轮换的动态验证码保护</p>
            </div>
            <button
              v-if="!totpEnabled && !totpSetupSvg"
              type="button"
              class="px-3.5 py-2 rounded-xl text-xs font-semibold bg-primary text-primary-fg cursor-pointer"
              @click="beginTotp"
            >
              开始绑定 2FA
            </button>
            <button
              v-else-if="totpEnabled"
              type="button"
              class="px-3.5 py-2 rounded-xl text-xs font-semibold bg-rose-500/15 text-rose-600 cursor-pointer"
              @click="disableTotp"
            >
              关闭 2FA
            </button>
          </div>

          <div v-if="totpSetupSvg" class="p-4 rounded-xl bg-muted/50 border border-border space-y-3 text-xs">
            <div
              class="w-40 h-40 bg-white p-2 rounded-xl mx-auto [&>svg]:w-full [&>svg]:h-full"
              v-html="totpSetupSvg"
            />
            <div class="text-center font-mono text-muted-fg">密钥: {{ totpSecret }}</div>
            <div class="flex items-center gap-2 max-w-xs mx-auto">
              <input
                v-model="totpConfirmCode"
                type="text"
                maxlength="6"
                placeholder="输入 6 位验证码"
                class="flex-1 px-3 py-1.5 rounded-lg bg-card border border-border font-mono text-center"
              />
              <button
                type="button"
                class="px-3 py-1.5 rounded-lg bg-primary text-primary-fg font-semibold cursor-pointer"
                @click="confirmTotp"
              >
                确认激活
              </button>
            </div>
          </div>

          <div v-if="recoveryCodes.length > 0" class="p-3.5 rounded-xl bg-amber-500/12 border border-amber-500/30 space-y-2 text-xs">
            <div class="font-semibold text-amber-700 dark:text-amber-300">
              请立即保存以下一次性恢复码：
            </div>
            <div class="grid grid-cols-2 sm:grid-cols-4 gap-1.5 font-mono">
              <span v-for="c in recoveryCodes" :key="c" class="px-2 py-1 rounded bg-card text-center">
                {{ c }}
              </span>
            </div>
          </div>
        </div>
      </div>

      <!-- Gateway -->
      <div v-if="activeSection === 'gateway'" class="card-elevated p-6 space-y-4 text-xs">
        <div>
          <h2 class="text-base font-semibold">NTQQ 签名与媒体网关</h2>
          <p class="text-xs text-muted-fg">配置 Lagrange 兼容 SSO 签名服务地址与 Highway 并发参数</p>
        </div>

        <label class="block space-y-1">
          <span class="text-muted-fg">Linux NTQQ Sign Provider URL</span>
          <input
            v-model="signUrl"
            type="text"
            class="w-full px-3 py-2 rounded-xl bg-muted/60 border border-border font-mono"
          />
        </label>

        <label class="block space-y-1">
          <span class="text-muted-fg">音乐卡片签名地址 (可选)</span>
          <input
            v-model="musicSignUrl"
            type="text"
            placeholder="留空使用内置 structmsg 卡片回退"
            class="w-full px-3 py-2 rounded-xl bg-muted/60 border border-border font-mono"
          />
        </label>

        <label class="block space-y-1">
          <span class="text-muted-fg">BDH Highway 上传并发数</span>
          <input
            v-model.number="videoUploadConcurrency"
            type="number"
            min="1"
            max="8"
            class="w-36 px-3 py-2 rounded-xl bg-muted/60 border border-border font-mono tabular-nums"
          />
        </label>

        <button
          type="button"
          class="px-4 py-2 rounded-xl bg-primary text-primary-fg font-semibold cursor-pointer"
          @click="saveGateway"
        >
          保存网关配置
        </button>
      </div>

      <!-- Storage -->
      <div v-if="activeSection === 'storage'" class="card-elevated p-6 space-y-4 text-xs">
        <div class="flex items-center justify-between">
          <div>
            <h2 class="text-base font-semibold">SQLite 存储与临时文件管理</h2>
            <p class="text-muted-fg">
              总计托管空间：{{ storage ? formatBytes(storage.totals.managedBytes) : '--' }}
            </p>
          </div>
          <div class="flex gap-2">
            <button
              type="button"
              class="px-3 py-1.5 rounded-xl bg-muted hover:bg-accent cursor-pointer"
              @click="cleanupStorage('temporary')"
            >
              清理临时上传 ({{ storage ? formatBytes(storage.totals.temporaryBytes) : '0 B' }})
            </button>
            <button
              type="button"
              class="px-3 py-1.5 rounded-xl bg-muted hover:bg-accent cursor-pointer"
              @click="cleanupStorage('logs')"
            >
              清空内存日志
            </button>
          </div>
        </div>

        <div class="space-y-2.5">
          <div
            v-for="row in storage?.accounts || []"
            :key="row.uin"
            class="p-3.5 rounded-xl border border-border bg-muted/35 flex flex-wrap items-center justify-between gap-2"
          >
            <div>
              <div class="font-semibold">
                {{ row.nickname }} <span class="font-mono text-muted-fg">({{ row.uin }})</span>
              </div>
              <div class="text-muted-fg tabular-nums mt-0.5">
                消息 {{ row.messageCount }} 条 ({{ formatBytes(row.messagesBytes) }}) · 媒体索引 {{ formatBytes(row.mediaBytes) }}
              </div>
            </div>
            <button
              type="button"
              class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg text-rose-500 hover:bg-rose-500/15 cursor-pointer"
              @click="cleanupStorage('account', row.uin, 'messages')"
            >
              <Trash2 class="w-3.5 h-3.5" />
              <span>清空消息表</span>
            </button>
          </div>
        </div>
      </div>

      <!-- About -->
      <div v-if="activeSection === 'about'" class="card-elevated p-6 space-y-3 text-xs leading-relaxed">
        <h2 class="text-base font-semibold">关于 ntqq_protocol_rs</h2>
        <p class="text-muted-fg">
          本项目采用纯 Rust 异步架构实现 NTQQ 协议与 OneBot v11 标准接入层，并提供基于 Vue 3 + Tailwind CSS v4 的现代化 Web 管理界面。
        </p>
        <ul class="list-disc pl-5 space-y-1 text-muted-fg">
          <li>协议核心参照 <strong>Lagrange.Core (v2)</strong>：TEA、Secp192K1/Prime256V1 ECDH、AES-GCM、WtLogin 扫码/快速登录、OIDB 业务服务与 NTV2 RichMedia Highway 上传下载。</li>
          <li>OneBot 与控制台参照 <strong>SnowLuma</strong>：有符号 32 位确定性消息 ID、CQ 码编解码、SQLite WAL 存储、HTTP/SSE/Webhook/正反向 WS 热重载适配器与四合一实时调试台。</li>
        </ul>
      </div>
    </div>
  </div>
</template>
