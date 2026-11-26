<script setup lang="ts">
import { ref } from 'vue'
import { useRouter } from 'vue-router'
import { Bot, Eye, EyeOff } from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import {
  ensureAccountsLoaded,
  pushToast,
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
    pushToast('请输入管理员密码', 'error')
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
      pushToast(res.message || '请输入双因素验证码', 'info')
      return
    }

    if (res.success && res.token) {
      setAuthSession(res.token, Boolean(res.mustChangePassword))
      await ensureAccountsLoaded()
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
  <div class="min-h-dvh bg-md-surface flex items-center justify-center p-4">
    <form
      class="w-full max-w-sm md-pane p-7 space-y-6"
      @submit.prevent="handleLogin"
    >
      <div class="flex flex-col items-center text-center space-y-2.5">
        <div
          class="w-12 h-12 rounded-2xl bg-md-primary-container text-md-on-primary-container flex items-center justify-center"
        >
          <Bot class="w-6 h-6" />
        </div>
        <div>
          <h1 class="md-headline">XBot</h1>
          <p class="md-caption mt-0.5">请输入管理员凭据以继续</p>
        </div>
      </div>

      <div class="space-y-4">
        <div class="space-y-1.5">
          <label class="md-label text-md-on-surface-variant block">密码</label>
          <div class="relative">
            <input
              v-model="password"
              :type="showPassword ? 'text' : 'password'"
              autocomplete="current-password"
              placeholder="管理员登录密码"
              class="md-field pr-10"
            />
            <button
              type="button"
              class="md-icon-btn md-icon-btn-sm absolute right-1.5 top-1/2 -translate-y-1/2"
              :title="showPassword ? '隐藏密码' : '显示密码'"
              @click="showPassword = !showPassword"
            >
              <EyeOff v-if="showPassword" class="w-4 h-4" />
              <Eye v-else class="w-4 h-4" />
            </button>
          </div>
        </div>

        <div v-if="needsTotp" class="md-pane-high p-3.5 space-y-2.5">
          <div class="flex items-center justify-between">
            <span class="md-label">
              {{ useRecovery ? '一次性恢复码' : '两步验证码' }}
            </span>
            <button
              type="button"
              class="md-btn-text md-btn-sm"
              @click="useRecovery = !useRecovery"
            >
              {{ useRecovery ? '使用动态码' : '使用恢复码' }}
            </button>
          </div>

          <input
            v-if="!useRecovery"
            v-model="totp"
            type="text"
            inputmode="numeric"
            maxlength="6"
            placeholder="000000"
            class="md-field font-mono tracking-widest text-center"
          />
          <input
            v-else
            v-model="recoveryCode"
            type="text"
            placeholder="XXXX-XXXX"
            class="md-field font-mono tracking-wider text-center"
          />
        </div>
      </div>

      <button
        type="submit"
        class="md-btn-filled w-full"
        :disabled="submitting"
      >
        {{ submitting ? '验证中...' : '登录' }}
      </button>

      <p class="md-caption text-center">
        初始密码见进程启动日志或 <code class="font-mono">config/web.json</code>
      </p>
    </form>
  </div>
</template>
