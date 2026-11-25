<script setup lang="ts">
import { ref } from 'vue'
import { useRouter } from 'vue-router'
import { Bot, Eye, EyeOff, ShieldCheck } from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import { pushToast, refreshAccountsAndConnections, setAuthSession } from '../stores/app'

const router = useRouter()

const password = ref('')
const showPwd = ref(false)
const needsTotp = ref(false)
const totpCode = ref('')
const recoveryMode = ref(false)
const recoveryCode = ref('')
const loading = ref(false)
const errorMsg = ref('')

async function handleSubmit() {
  if (!password.value.trim()) {
    errorMsg.value = '请输入管理员密码'
    return
  }
  loading.value = true
  errorMsg.value = ''

  try {
    const res = await apiFetch<{
      success: boolean
      token?: string
      mustChangePassword?: boolean
      needsTotp?: boolean
      message?: string
    }>('/api/login', {
      method: 'POST',
      body: JSON.stringify({
        password: password.value,
        totp: !recoveryMode.value && needsTotp.value ? totpCode.value : undefined,
        recoveryCode:
          recoveryMode.value && needsTotp.value ? recoveryCode.value : undefined,
      }),
    })

    if (res.needsTotp) {
      needsTotp.value = true
      errorMsg.value = ''
      pushToast('请输入双因素动态验证码', 'info')
      return
    }

    if (res.success && res.token) {
      setAuthSession(res.token, Boolean(res.mustChangePassword))
      await refreshAccountsAndConnections()
      pushToast('欢迎进入管理控制台', 'success')
      await router.push('/')
    } else {
      errorMsg.value = res.message || '身份认证失败'
    }
  } catch (e) {
    errorMsg.value = e instanceof Error ? e.message : '登录请求异常'
  } finally {
    loading.value = false
  }
}
</script>

<template>
  <div
    class="min-h-dvh flex items-center justify-center p-4 sm:p-6 bg-md-surface-container text-md-on-surface"
  >
    <!-- Google Material 3 Two-Column Sign-In Surface -->
    <div
      class="w-full max-w-4xl rounded-[28px] bg-md-surface-container-lowest p-7 sm:p-10 shadow-[var(--md-elevation-1)] grid grid-cols-1 md:grid-cols-12 gap-8 items-center"
    >
      <!-- Left Brand & Context Pane -->
      <div class="md:col-span-6 space-y-4">
        <div
          class="w-12 h-12 rounded-2xl bg-md-primary-container text-md-on-primary-container flex items-center justify-center"
        >
          <Bot class="w-6 h-6" />
        </div>

        <div class="space-y-2">
          <h1 class="md-headline-medium">登录管理控制台</h1>
          <p class="md-body-medium text-md-on-surface-variant leading-relaxed">
            使用管理员凭据访问 <strong>SnowLagrange</strong> 多账号 NTQQ 协议引擎与 OneBot v11 网关。
          </p>
        </div>

        <div
          class="p-4 rounded-2xl bg-md-surface-container-low space-y-1.5 md-body-small text-md-on-surface-variant"
        >
          <div class="flex items-center gap-1.5 font-medium text-md-on-surface">
            <ShieldCheck class="w-4 h-4 text-md-primary" />
            <span>初始密码获取说明</span>
          </div>
          <p class="leading-relaxed">
            首次启动时服务端会自动生成随机密码并打印在终端日志中，也可通过环境变量
            <code class="font-mono px-1.5 py-0.5 rounded bg-md-surface-container-high text-md-on-surface">
              NTQQ_WEBUI_PASSWORD
            </code>
            预设。
          </p>
        </div>
      </div>

      <!-- Right Form Pane -->
      <form class="md:col-span-6 space-y-5" @submit.prevent="handleSubmit">
        <div class="space-y-1.5">
          <label class="md-label-large text-md-on-surface-variant block">
            管理员密码
          </label>
          <div class="relative">
            <input
              v-model="password"
              :type="showPwd ? 'text' : 'password'"
              placeholder="输入控制台密码"
              class="md-input !pr-11 !h-12"
              autocomplete="current-password"
            />
            <button
              type="button"
              class="md-icon-btn !w-9 !h-9 absolute right-1.5 top-1/2 -translate-y-1/2"
              @click="showPwd = !showPwd"
            >
              <EyeOff v-if="showPwd" class="w-4.5 h-4.5" />
              <Eye v-else class="w-4.5 h-4.5" />
            </button>
          </div>
        </div>

        <!-- Optional 2FA Step -->
        <div v-if="needsTotp" class="space-y-3 pt-1">
          <div class="flex items-center justify-between">
            <span class="md-label-large text-md-on-surface-variant">
              双因素身份验证
            </span>
            <div class="md-segmented">
              <button
                type="button"
                class="md-segmented-item !h-8 !px-3 !text-xs"
                :class="!recoveryMode ? 'md-segmented-active' : ''"
                @click="recoveryMode = false"
              >
                动态口令
              </button>
              <button
                type="button"
                class="md-segmented-item !h-8 !px-3 !text-xs"
                :class="recoveryMode ? 'md-segmented-active' : ''"
                @click="recoveryMode = true"
              >
                恢复码
              </button>
            </div>
          </div>

          <input
            v-if="!recoveryMode"
            v-model="totpCode"
            type="text"
            maxlength="6"
            placeholder="6 位动态验证码"
            class="md-input !h-12 font-mono tracking-widest text-center tabular-nums"
          />
          <input
            v-else
            v-model="recoveryCode"
            type="text"
            placeholder="输入 10 位一次性恢复码"
            class="md-input !h-12 font-mono"
          />
        </div>

        <div
          v-if="errorMsg"
          class="px-4 py-3 rounded-2xl bg-md-error-container text-md-on-error-container md-body-small"
        >
          {{ errorMsg }}
        </div>

        <div class="flex items-center justify-end gap-3 pt-2">
          <button
            type="submit"
            :disabled="loading"
            class="md-btn-filled !h-11 !px-7"
          >
            {{ loading ? '验证中...' : '登录控制台' }}
          </button>
        </div>
      </form>
    </div>
  </div>
</template>
