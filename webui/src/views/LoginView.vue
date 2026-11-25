<script setup lang="ts">
import { ref } from 'vue'
import { useRouter } from 'vue-router'
import { Sparkles, Lock, KeyRound, Eye, EyeOff } from 'lucide-vue-next'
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
    errorMsg.value = '请输入控制台密码'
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
        recoveryCode: recoveryMode.value && needsTotp.value ? recoveryCode.value : undefined,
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
      pushToast('欢迎回来！', 'success')
      await router.push('/')
    } else {
      errorMsg.value = res.message || '认证失败'
    }
  } catch (e) {
    errorMsg.value = e instanceof Error ? e.message : '登录请求失败'
  } finally {
    loading.value = false
  }
}
</script>

<template>
  <div class="min-h-dvh flex items-center justify-center p-4 bg-background relative overflow-hidden">
    <!-- Subtle SnowLuma Lavender Ambient Glow -->
    <div
      class="absolute -top-32 -left-32 w-96 h-96 rounded-full bg-primary/15 blur-3xl pointer-events-none"
    />
    <div
      class="absolute -bottom-32 -right-32 w-96 h-96 rounded-full bg-primary/10 blur-3xl pointer-events-none"
    />

    <div
      class="w-full max-w-md rounded-2xl border border-border bg-card/85 backdrop-blur-2xl shadow-xl p-7 space-y-6 relative z-10"
    >
      <div class="flex flex-col items-center text-center space-y-2">
        <div
          class="w-12 h-12 rounded-2xl bg-primary text-primary-fg flex items-center justify-center shadow-md"
        >
          <Sparkles class="w-6 h-6" />
        </div>
        <h1 class="text-xl font-bold tracking-tight">SnowLagrange 控制台</h1>
        <p class="text-xs text-muted-fg">
          NTQQ 协议运行时 · OneBot v11 标准网关
        </p>
      </div>

      <form class="space-y-4" @submit.prevent="handleSubmit">
        <div class="space-y-1.5">
          <label class="text-xs font-medium text-muted-fg flex items-center gap-1.5">
            <Lock class="w-3.5 h-3.5" />
            <span>管理员密码</span>
          </label>
          <div class="relative">
            <input
              v-model="password"
              :type="showPwd ? 'text' : 'password'"
              placeholder="首次启动请查看服务端终端日志中的初始密码"
              class="w-full px-3.5 py-2.5 pr-10 rounded-xl text-sm bg-muted/60 border border-border focus:outline-none focus:border-primary transition"
              autocomplete="current-password"
            />
            <button
              type="button"
              class="absolute right-2.5 top-1/2 -translate-y-1/2 p-1 text-muted-fg hover:text-foreground cursor-pointer"
              @click="showPwd = !showPwd"
            >
              <EyeOff v-if="showPwd" class="w-4 h-4" />
              <Eye v-else class="w-4 h-4" />
            </button>
          </div>
        </div>

        <div v-if="needsTotp" class="space-y-2 pt-1">
          <div class="flex items-center justify-between">
            <label class="text-xs font-medium text-muted-fg flex items-center gap-1.5">
              <KeyRound class="w-3.5 h-3.5" />
              <span>{{ recoveryMode ? '一次性恢复码' : '6 位动态口令 (TOTP)' }}</span>
            </label>
            <button
              type="button"
              class="text-xs text-primary hover:underline cursor-pointer"
              @click="recoveryMode = !recoveryMode"
            >
              {{ recoveryMode ? '改用动态验证码' : '使用恢复码' }}
            </button>
          </div>

          <input
            v-if="!recoveryMode"
            v-model="totpCode"
            type="text"
            maxlength="6"
            placeholder="000000"
            class="w-full px-3.5 py-2.5 rounded-xl text-sm font-mono tracking-widest text-center bg-muted/60 border border-border focus:outline-none focus:border-primary tabular-nums"
          />
          <input
            v-else
            v-model="recoveryCode"
            type="text"
            placeholder="输入 10 位大写十六进制恢复码"
            class="w-full px-3.5 py-2.5 rounded-xl text-sm font-mono bg-muted/60 border border-border focus:outline-none focus:border-primary"
          />
        </div>

        <div
          v-if="errorMsg"
          class="px-3.5 py-2.5 rounded-xl text-xs bg-rose-500/12 border border-rose-500/30 text-rose-600 dark:text-rose-300"
        >
          {{ errorMsg }}
        </div>

        <button
          type="submit"
          :disabled="loading"
          class="w-full py-2.5 rounded-xl bg-primary text-primary-fg text-sm font-semibold shadow-sm hover:opacity-95 active:scale-[0.98] transition disabled:opacity-60 cursor-pointer"
        >
          {{ loading ? '正在验证...' : '登录管理控制台' }}
        </button>
      </form>

      <p class="text-[11px] text-center text-muted-fg leading-relaxed">
        首次启动时服务端会自动生成随机密码并输出在启动日志中，也可通过环境变量
        <code class="font-mono px-1 py-0.5 rounded bg-muted">NTQQ_WEBUI_PASSWORD</code> 预设。
      </p>
    </div>
  </div>
</template>
