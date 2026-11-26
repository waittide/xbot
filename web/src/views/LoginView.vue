<script setup lang="ts">
import { ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  ArrowRight,
  Bot,
  Eye,
  EyeOff,
  KeyRound,
  Layers,
  Lock,
  ShieldCheck,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import {
  pushToast,
  refreshAccountsAndConnections,
  setAuthSession,
} from '../stores/app'

const router = useRouter()

const password = ref('')
const totp = ref('')
const recoveryCode = ref('')
const needsTotp = ref(false)
const useRecovery = ref(false)
const showPassword = ref(false)
const submitting = ref(false)

interface LoginResp {
  success?: boolean
  token?: string
  mustChangePassword?: boolean
  needsTotp?: boolean
  message?: string
}

async function handleLogin() {
  if (!password.value.trim()) {
    pushToast('请输入控制台管理员密码', 'error')
    return
  }
  submitting.value = true
  try {
    const res = await apiFetch<LoginResp>('/api/login', {
      method: 'POST',
      body: JSON.stringify({
        password: password.value,
        totp: !useRecovery.value && totp.value.trim() ? totp.value.trim() : undefined,
        recoveryCode:
          useRecovery.value && recoveryCode.value.trim()
            ? recoveryCode.value.trim()
            : undefined,
      }),
    })

    if (res.needsTotp) {
      needsTotp.value = true
      pushToast(res.message || '请输入双因素动态验证码', 'info')
      return
    }

    if (res.success && res.token) {
      setAuthSession(res.token, Boolean(res.mustChangePassword))
      await refreshAccountsAndConnections()
      pushToast('登录成功，欢迎进入 XBot 控制台', 'success')
      await router.push('/')
      return
    }

    pushToast(res.message || '登录未通过，请重试', 'error')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '登录请求失败', 'error')
  } finally {
    submitting.value = false
  }
}
</script>

<template>
  <div
    class="min-h-dvh bg-md-surface-container flex items-center justify-center p-4 md:p-8"
  >
    <div
      class="w-full max-w-4xl grid grid-cols-1 md:grid-cols-12 rounded-[28px] bg-md-surface border border-md-outline-variant/50 shadow-[var(--md-elevation-2)] overflow-hidden"
    >
      <!-- Left MD3 Tonal Hero Panel -->
      <div
        class="md:col-span-5 bg-md-primary-container text-md-on-primary-container p-7 md:p-9 flex flex-col justify-between gap-8"
      >
        <div class="space-y-5">
          <div
            class="w-12 h-12 rounded-2xl bg-md-primary text-md-on-primary flex items-center justify-center shadow-[var(--md-elevation-1)]"
          >
            <Bot class="w-6 h-6" />
          </div>
          <div class="space-y-2">
            <div class="md-label-medium uppercase tracking-wider opacity-80">
              OneBot v11 · Hexagonal Core
            </div>
            <h1 class="md-headline-medium">XBot 网关控制台</h1>
            <p class="md-body-medium opacity-85 leading-relaxed">
              基于 Rust 领域驱动设计（DDD）构建的标准 OneBot v11 北向网关，解耦底层南向即时通讯协议适配器。
            </p>
          </div>
        </div>

        <div class="space-y-3">
          <div
            class="flex items-start gap-3 rounded-2xl bg-md-surface/55 text-md-on-surface p-3.5"
          >
            <Layers class="w-4.5 h-4.5 text-md-primary shrink-0 mt-0.5" />
            <div class="md-body-small">
              <div class="font-medium">可插拔多协议架构</div>
              <div class="text-md-on-surface-variant mt-0.5">
                内置本地 Sandbox 完整仿真会话与 QQ (NTQQ Linux/PC) 协议支持，按需扩展任意协议。
              </div>
            </div>
          </div>

          <div
            class="flex items-start gap-3 rounded-2xl bg-md-surface/55 text-md-on-surface p-3.5"
          >
            <ShieldCheck class="w-4.5 h-4.5 text-md-primary shrink-0 mt-0.5" />
            <div class="md-body-small">
              <div class="font-medium">初始密码查看方式</div>
              <div class="text-md-on-surface-variant mt-0.5">
                请查看进程启动日志、环境变量
                <code class="font-mono text-md-primary">XBOT_WEB_PASSWORD</code>
                或 <code class="font-mono">config/web.json</code>。
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- Right Login Form -->
      <form
        class="md:col-span-7 p-7 md:p-10 flex flex-col justify-center space-y-6"
        @submit.prevent="handleLogin"
      >
        <div class="space-y-1.5">
          <h2 class="md-headline-small">管理员身份验证</h2>
          <p class="md-body-medium text-md-on-surface-variant">
            使用 Scrypt 密码校验与可选 TOTP 双因素保护您的网关实例
          </p>
        </div>

        <div class="space-y-4">
          <div class="space-y-1.5">
            <label class="md-label-large flex items-center gap-1.5">
              <Lock class="w-4 h-4 text-md-primary" />
              <span>管理员密码</span>
            </label>
            <div class="relative">
              <input
                v-model="password"
                :type="showPassword ? 'text' : 'password'"
                autocomplete="current-password"
                placeholder="输入控制台登录密码"
                class="md-input !pr-11"
              />
              <button
                type="button"
                class="md-icon-btn !w-9 !h-9 absolute right-1 top-1/2 -translate-y-1/2"
                :title="showPassword ? '隐藏密码' : '显示密码'"
                @click="showPassword = !showPassword"
              >
                <EyeOff v-if="showPassword" class="w-4 h-4" />
                <Eye v-else class="w-4 h-4" />
              </button>
            </div>
          </div>

          <div v-if="needsTotp" class="md-card-tonal p-4 space-y-3">
            <div class="flex items-center justify-between">
              <span class="md-label-large flex items-center gap-1.5">
                <KeyRound class="w-4 h-4 text-md-primary" />
                <span>{{ useRecovery ? '一次性恢复码' : 'TOTP 6 位动态验证码' }}</span>
              </span>
              <button
                type="button"
                class="md-btn-text !h-7 !px-2.5 !text-xs"
                @click="useRecovery = !useRecovery"
              >
                {{ useRecovery ? '改用验证器动态码' : '使用恢复码登录' }}
              </button>
            </div>

            <input
              v-if="!useRecovery"
              v-model="totp"
              type="text"
              inputmode="numeric"
              maxlength="6"
              placeholder="000000"
              class="md-input font-mono tracking-widest text-center !text-base"
            />
            <input
              v-else
              v-model="recoveryCode"
              type="text"
              placeholder="XXXX-XXXX"
              class="md-input font-mono tracking-wider text-center"
            />
          </div>
        </div>

        <div class="pt-1 flex items-center justify-end">
          <button
            type="submit"
            class="md-btn-filled w-full sm:w-auto !h-11 !px-7"
            :disabled="submitting"
          >
            <span>{{ submitting ? '正在验证...' : '进入控制台' }}</span>
            <ArrowRight class="w-4 h-4" />
          </button>
        </div>
      </form>
    </div>
  </div>
</template>
