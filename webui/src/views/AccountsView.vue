<script setup lang="ts">
import { ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import {
  QrCode,
  FlaskConical,
  RefreshCw,
  Power,
  Trash2,
  Network,
  X,
} from 'lucide-vue-next'
import { apiFetch } from '../api/client'
import type { QrLoginSession } from '../api/types'
import { appStore, pushToast, refreshAccountsAndConnections } from '../stores/app'

const router = useRouter()

const showQrModal = ref(false)
const qrProtocol = ref<'Linux' | 'MacOs' | 'Windows'>('Linux')
const qrLoading = ref(false)
const qrError = ref('')

const showSandboxModal = ref(false)
const sandboxUin = ref('')
const sandboxNick = ref('SnowLagrange-Bot')
const sandboxLoading = ref(false)

watch(
  () => appStore.qrSession?.state,
  (st) => {
    if (st === 'confirmed' && showQrModal.value) {
      pushToast('扫码登录成功！账号已上线', 'success')
      showQrModal.value = false
      void refreshAccountsAndConnections()
    }
  },
)

async function startQrCodeFlow() {
  qrLoading.value = true
  qrError.value = ''
  appStore.qrSession = null
  try {
    const res = await apiFetch<{ success: boolean; session: QrLoginSession }>(
      '/api/accounts/qrcode/create',
      {
        method: 'POST',
        body: JSON.stringify({ protocol: qrProtocol.value }),
      },
    )
    appStore.qrSession = res.session
  } catch (e) {
    qrError.value = e instanceof Error ? e.message : '拉取二维码失败'
  } finally {
    qrLoading.value = false
  }
}

function openQrModal() {
  showQrModal.value = true
  void startQrCodeFlow()
}

async function submitSandbox() {
  sandboxLoading.value = true
  try {
    const uinNum = sandboxUin.value.trim() ? Number(sandboxUin.value.trim()) : undefined
    await apiFetch('/api/accounts/sandbox', {
      method: 'POST',
      body: JSON.stringify({
        uin: uinNum,
        nickname: sandboxNick.value.trim() || undefined,
      }),
    })
    showSandboxModal.value = false
    sandboxUin.value = ''
    await refreshAccountsAndConnections()
    pushToast('沙盒机器人已创建并上线', 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '创建沙盒失败', 'error')
  } finally {
    sandboxLoading.value = false
  }
}

async function connectAcc(uin: string) {
  try {
    await apiFetch(`/api/accounts/${uin}/connect`, { method: 'POST' })
    await refreshAccountsAndConnections()
    pushToast(`账号 ${uin} 已连接`, 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '连接失败', 'error')
  }
}

async function disconnectAcc(uin: string) {
  try {
    await apiFetch(`/api/accounts/${uin}/disconnect`, { method: 'POST' })
    await refreshAccountsAndConnections()
    pushToast(`账号 ${uin} 已下线`, 'info')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '下线失败', 'error')
  }
}

async function removeAcc(uin: string) {
  if (!window.confirm(`确定要移除账号 ${uin} 并清理其登录凭据吗？`)) return
  try {
    await apiFetch(`/api/accounts/${uin}`, { method: 'DELETE' })
    await refreshAccountsAndConnections()
    pushToast(`已移除账号 ${uin}`, 'info')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '移除失败', 'error')
  }
}
</script>

<template>
  <div class="space-y-5 max-w-7xl mx-auto">
    <!-- Action Toolbar -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="text-xs text-muted-fg">
        支持基于 Lagrange NTQQ v2 协议扫码接入多账号，或创建本地沙盒实例离线验证 OneBot 消费端。
      </div>
      <div class="flex items-center gap-2">
        <button
          type="button"
          class="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-card border border-border hover:bg-accent transition active:scale-[0.98] cursor-pointer"
          @click="showSandboxModal = true"
        >
          <FlaskConical class="w-4 h-4 text-primary" />
          <span>新建沙盒测试号</span>
        </button>
        <button
          type="button"
          class="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-primary text-primary-fg shadow-xs hover:opacity-95 transition active:scale-[0.98] cursor-pointer"
          @click="openQrModal"
        >
          <QrCode class="w-4 h-4" />
          <span>扫码接入 QQ 账号</span>
        </button>
      </div>
    </div>

    <!-- Empty State -->
    <div
      v-if="appStore.accounts.length === 0"
      class="card-elevated py-16 px-4 text-center space-y-3"
    >
      <QrCode class="w-10 h-10 mx-auto text-primary opacity-80" />
      <div class="text-sm font-semibold">当前暂无已添加的机器人账号</div>
      <p class="text-xs text-muted-fg max-w-md mx-auto">
        点击右上角「扫码接入 QQ 账号」使用手机 QQ 扫码登录，或点击「新建沙盒测试号」立即在本地体验全部 OneBot v11 功能。
      </p>
    </div>

    <!-- Account Cards Grid -->
    <div v-else class="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-4">
      <div
        v-for="acc in appStore.accounts"
        :key="acc.uin"
        class="card-elevated p-5 flex flex-col justify-between space-y-4"
      >
        <div class="flex items-start justify-between gap-3">
          <div class="flex items-center gap-3.5 min-w-0">
            <img
              :src="`/avatar/${acc.uin}`"
              :alt="acc.nickname"
              class="w-12 h-12 rounded-full border border-border object-cover shrink-0 bg-muted"
            />
            <div class="min-w-0">
              <div class="font-semibold text-base truncate">{{ acc.nickname }}</div>
              <div class="text-xs font-mono text-muted-fg tabular-nums">
                {{ acc.uin }}
              </div>
              <div class="flex items-center gap-1.5 mt-1">
                <span class="text-[11px] px-2 py-0.5 rounded-md bg-muted text-muted-fg font-mono">
                  {{ acc.mode === 'sandbox' ? 'Sandbox' : acc.protocol }}
                </span>
                <span class="text-[11px] text-muted-fg truncate">
                  {{ acc.deviceName }}
                </span>
              </div>
            </div>
          </div>

          <span
            class="px-2.5 py-0.5 rounded-full text-xs font-medium shrink-0"
            :class="{
              'bg-emerald-500/15 text-emerald-600 dark:text-emerald-400':
                acc.status === 'online',
              'bg-rose-500/15 text-rose-600 dark:text-rose-400':
                acc.status === 'error',
              'bg-muted text-muted-fg': acc.status === 'offline',
            }"
          >
            {{
              acc.status === 'online'
                ? '已在线'
                : acc.status === 'error'
                  ? '连接异常'
                  : '已离线'
            }}
          </span>
        </div>

        <div
          v-if="acc.lastError"
          class="px-3 py-2 rounded-lg text-xs bg-rose-500/10 border border-rose-500/25 text-rose-600 dark:text-rose-300 break-all"
        >
          {{ acc.lastError }}
        </div>

        <div class="pt-2 border-t border-border/60 flex items-center justify-between gap-2">
          <button
            type="button"
            class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium bg-muted hover:bg-accent transition cursor-pointer"
            @click="router.push(`/config?uin=${acc.uin}`)"
          >
            <Network class="w-3.5 h-3.5 text-primary" />
            <span>节点配置</span>
          </button>

          <div class="flex items-center gap-1.5">
            <button
              v-if="acc.status !== 'online'"
              type="button"
              class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg text-xs font-medium bg-emerald-500/15 text-emerald-700 dark:text-emerald-300 hover:bg-emerald-500/25 transition cursor-pointer"
              @click="connectAcc(acc.uin)"
            >
              <RefreshCw class="w-3.5 h-3.5" />
              <span>上线</span>
            </button>
            <button
              v-else
              type="button"
              class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg text-xs font-medium bg-amber-500/15 text-amber-700 dark:text-amber-300 hover:bg-amber-500/25 transition cursor-pointer"
              @click="disconnectAcc(acc.uin)"
            >
              <Power class="w-3.5 h-3.5" />
              <span>下线</span>
            </button>

            <button
              type="button"
              class="p-1.5 rounded-lg text-muted-fg hover:text-rose-500 hover:bg-rose-500/15 transition cursor-pointer"
              title="移除账号"
              @click="removeAcc(acc.uin)"
            >
              <Trash2 class="w-4 h-4" />
            </button>
          </div>
        </div>
      </div>
    </div>

    <!-- QR Code Login Modal -->
    <div
      v-if="showQrModal"
      class="fixed inset-0 z-50 bg-black/45 backdrop-blur-xs flex items-center justify-center p-4"
      @click="showQrModal = false"
    >
      <div
        class="w-full max-w-md rounded-2xl border border-border bg-card p-6 space-y-4 shadow-2xl"
        @click.stop
      >
        <div class="flex items-center justify-between">
          <h3 class="text-base font-semibold">扫码登录 NTQQ 协议</h3>
          <button
            type="button"
            class="p-1 rounded-lg hover:bg-accent cursor-pointer"
            @click="showQrModal = false"
          >
            <X class="w-4 h-4" />
          </button>
        </div>

        <div class="flex items-center gap-2">
          <span class="text-xs text-muted-fg">协议端类型：</span>
          <button
            v-for="p in (['Linux', 'MacOs', 'Windows'] as const)"
            :key="p"
            type="button"
            class="px-2.5 py-1 rounded-lg text-xs font-medium border transition cursor-pointer"
            :class="
              qrProtocol === p
                ? 'bg-primary text-primary-fg border-primary'
                : 'bg-muted/60 border-border text-muted-fg hover:text-foreground'
            "
            @click="
              () => {
                qrProtocol = p
                startQrCodeFlow()
              }
            "
          >
            {{ p }}
          </button>
        </div>

        <div
          class="min-h-64 rounded-2xl border border-border bg-muted/40 flex flex-col items-center justify-center p-5 text-center space-y-3"
        >
          <div v-if="qrLoading" class="text-xs text-muted-fg animate-pulse">
            正在连接腾讯 MSF 网关获取登录二维码...
          </div>
          <div v-else-if="qrError" class="space-y-3">
            <p class="text-xs text-rose-500">{{ qrError }}</p>
            <button
              type="button"
              class="px-3 py-1.5 rounded-lg text-xs bg-primary text-primary-fg cursor-pointer"
              @click="startQrCodeFlow"
            >
              重试获取
            </button>
          </div>
          <template v-else-if="appStore.qrSession">
            <img
              v-if="appStore.qrSession.qrPngBase64"
              :src="`data:image/png;base64,${appStore.qrSession.qrPngBase64}`"
              alt="NTQQ QRCode"
              class="w-48 h-48 rounded-xl bg-white p-2 shadow-xs"
            />
            <div
              v-else-if="appStore.qrSession.qrSvg"
              class="w-48 h-48 rounded-xl bg-white p-2 shadow-xs overflow-hidden [&>svg]:w-full [&>svg]:h-full"
              v-html="appStore.qrSession.qrSvg"
            />
            <div class="text-xs font-medium">
              <span v-if="appStore.qrSession.state === 'waiting_scan'">
                请使用手机 QQ 扫描上方二维码
              </span>
              <span v-else-if="appStore.qrSession.state === 'scanned'" class="text-primary">
                已扫码，请在手机 QQ 上点击确认登录
              </span>
              <span v-else-if="appStore.qrSession.state === 'expired'" class="text-amber-500">
                二维码已过期，请点击下方刷新
              </span>
              <span v-else class="text-rose-500">
                状态: {{ appStore.qrSession.error || appStore.qrSession.state }}
              </span>
            </div>
            <button
              type="button"
              class="inline-flex items-center gap-1 text-xs text-primary hover:underline cursor-pointer"
              @click="startQrCodeFlow"
            >
              <RefreshCw class="w-3 h-3" />
              <span>刷新二维码</span>
            </button>
          </template>
        </div>
      </div>
    </div>

    <!-- Sandbox Bot Modal -->
    <div
      v-if="showSandboxModal"
      class="fixed inset-0 z-50 bg-black/45 backdrop-blur-xs flex items-center justify-center p-4"
      @click="showSandboxModal = false"
    >
      <div
        class="w-full max-w-md rounded-2xl border border-border bg-card p-6 space-y-4 shadow-2xl"
        @click.stop
      >
        <div class="flex items-center justify-between">
          <h3 class="text-base font-semibold">新建本地沙盒测试机器人</h3>
          <button
            type="button"
            class="p-1 rounded-lg hover:bg-accent cursor-pointer"
            @click="showSandboxModal = false"
          >
            <X class="w-4 h-4" />
          </button>
        </div>
        <p class="text-xs text-muted-fg">
          沙盒账号预置测试好友（Alice / Bob）与测试群（888001），无需外网 QQ 登录即可完整测试 OneBot v11 HTTP/WS 接入、CQ 码收发与 SQLite 消息存储。
        </p>

        <div class="space-y-3">
          <label class="block space-y-1">
            <span class="text-xs text-muted-fg">测试 QQ 号 (留空自动分配)</span>
            <input
              v-model="sandboxUin"
              type="number"
              placeholder="例如 100861001"
              class="w-full px-3 py-2 rounded-xl text-sm bg-muted/60 border border-border focus:outline-none focus:border-primary tabular-nums"
            />
          </label>
          <label class="block space-y-1">
            <span class="text-xs text-muted-fg">机器人昵称</span>
            <input
              v-model="sandboxNick"
              type="text"
              class="w-full px-3 py-2 rounded-xl text-sm bg-muted/60 border border-border focus:outline-none focus:border-primary"
            />
          </label>
        </div>

        <div class="flex justify-end gap-2 pt-2">
          <button
            type="button"
            class="px-3.5 py-2 rounded-xl text-xs bg-muted hover:bg-accent cursor-pointer"
            @click="showSandboxModal = false"
          >
            取消
          </button>
          <button
            type="button"
            :disabled="sandboxLoading"
            class="px-4 py-2 rounded-xl text-xs font-semibold bg-primary text-primary-fg hover:opacity-95 cursor-pointer"
            @click="submitSandbox"
          >
            {{ sandboxLoading ? '创建中...' : '立即创建并上线' }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
