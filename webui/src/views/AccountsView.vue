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
  Check,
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
      pushToast('扫码登录成功，账号已上线', 'success')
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
    pushToast(`账号 ${uin} 已连接上线`, 'success')
  } catch (e) {
    pushToast(e instanceof Error ? e.message : '连接失败', 'error')
  }
}

async function disconnectAcc(uin: string) {
  try {
    await apiFetch(`/api/accounts/${uin}/disconnect`, { method: 'POST' })
    await refreshAccountsAndConnections()
    pushToast(`账号 ${uin} 已安全下线`, 'info')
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
    <!-- Top Action Bar -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <p class="md-body-medium text-md-on-surface-variant">
        支持基于 Lagrange NTQQ v2 协议多账号并发扫码托管，或创建本地沙盒测试实例验证 OneBot 消费端。
      </p>
      <div class="flex flex-wrap items-center gap-2.5">
        <button
          type="button"
          class="md-btn-tonal"
          @click="showSandboxModal = true"
        >
          <FlaskConical class="w-4 h-4" />
          <span>新建沙盒测试号</span>
        </button>
        <button
          type="button"
          class="md-btn-filled"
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
      class="md-card-outlined py-16 px-6 text-center space-y-4"
    >
      <div
        class="w-14 h-14 mx-auto rounded-2xl bg-md-primary-container text-md-on-primary-container flex items-center justify-center"
      >
        <QrCode class="w-7 h-7" />
      </div>
      <div class="space-y-1">
        <div class="md-title-medium">暂无已托管的机器人账号</div>
        <p class="md-body-medium text-md-on-surface-variant max-w-md mx-auto">
          点击「扫码接入 QQ 账号」通过手机 QQ 扫码登录，或使用「新建沙盒测试号」在离线环境直接体验全部 OneBot v11 功能。
        </p>
      </div>
    </div>

    <!-- MD3 Account Cards Grid -->
    <div v-else class="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-4">
      <div
        v-for="acc in appStore.accounts"
        :key="acc.uin"
        class="md-card-elevated p-5 flex flex-col justify-between space-y-5"
      >
        <div class="flex items-start justify-between gap-3">
          <div class="flex items-center gap-3.5 min-w-0">
            <img
              :src="`/avatar/${acc.uin}`"
              :alt="acc.nickname"
              class="w-13 h-13 rounded-full border border-md-outline-variant object-cover shrink-0 bg-md-surface-container-high"
            />
            <div class="min-w-0">
              <div class="md-title-medium truncate">{{ acc.nickname }}</div>
              <div class="md-body-small text-md-on-surface-variant font-mono tabular-nums">
                {{ acc.uin }}
              </div>
              <div class="flex items-center gap-1.5 mt-1.5">
                <span
                  class="px-2.5 py-0.5 rounded-full md-label-small bg-md-secondary-container text-md-on-secondary-container font-mono"
                >
                  {{ acc.mode === 'sandbox' ? 'Sandbox' : acc.protocol }}
                </span>
                <span class="md-body-small text-md-on-surface-variant truncate">
                  {{ acc.deviceName }}
                </span>
              </div>
            </div>
          </div>

          <span
            class="px-3 py-1 rounded-full md-label-small shrink-0"
            :class="{
              'bg-md-primary-container text-md-on-primary-container':
                acc.status === 'online',
              'bg-md-error-container text-md-on-error-container':
                acc.status === 'error',
              'bg-md-surface-container-highest text-md-on-surface-variant':
                acc.status === 'offline',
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
          class="px-3.5 py-2.5 rounded-2xl bg-md-error-container text-md-on-error-container md-body-small break-all"
        >
          {{ acc.lastError }}
        </div>

        <div
          class="pt-3 border-t border-md-outline-variant/60 flex items-center justify-between gap-2"
        >
          <button
            type="button"
            class="md-btn-tonal !h-9 !px-4 !text-xs"
            @click="router.push(`/config?uin=${acc.uin}`)"
          >
            <Network class="w-4 h-4" />
            <span>节点配置</span>
          </button>

          <div class="flex items-center gap-1.5">
            <button
              v-if="acc.status !== 'online'"
              type="button"
              class="md-btn-filled !h-9 !px-4 !text-xs"
              @click="connectAcc(acc.uin)"
            >
              <RefreshCw class="w-3.5 h-3.5" />
              <span>上线</span>
            </button>
            <button
              v-else
              type="button"
              class="md-btn-outlined !h-9 !px-4 !text-xs"
              @click="disconnectAcc(acc.uin)"
            >
              <Power class="w-3.5 h-3.5" />
              <span>下线</span>
            </button>

            <button
              type="button"
              class="md-icon-btn !w-9 !h-9 hover:!text-md-error"
              title="移除账号"
              @click="removeAcc(acc.uin)"
            >
              <Trash2 class="w-4 h-4" />
            </button>
          </div>
        </div>
      </div>
    </div>

    <!-- MD3 Extra-Large 28px Dialog: QR Code Login -->
    <div
      v-if="showQrModal"
      class="md-dialog-scrim"
      @click="showQrModal = false"
    >
      <div class="md-dialog space-y-5" @click.stop>
        <div class="space-y-1">
          <h3 class="md-headline-small">扫码登录 NTQQ 协议</h3>
          <p class="md-body-medium text-md-on-surface-variant">
            选择目标桌面端协议签名类型，并使用手机 QQ 扫描二维码授权登录。
          </p>
        </div>

        <!-- MD3 Single-Select Segmented Button -->
        <div class="flex justify-center">
          <div class="md-segmented w-full">
            <button
              v-for="p in (['Linux', 'MacOs', 'Windows'] as const)"
              :key="p"
              type="button"
              class="md-segmented-item flex-1"
              :class="qrProtocol === p ? 'md-segmented-active' : ''"
              @click="
                () => {
                  qrProtocol = p
                  startQrCodeFlow()
                }
              "
            >
              <Check v-if="qrProtocol === p" class="w-4 h-4" />
              <span>{{ p }}</span>
            </button>
          </div>
        </div>

        <div
          class="min-h-64 rounded-3xl bg-md-surface-container flex flex-col items-center justify-center p-6 text-center space-y-3"
        >
          <div v-if="qrLoading" class="md-body-medium text-md-on-surface-variant animate-pulse">
            正在连接腾讯 MSF 网关获取二维码...
          </div>
          <div v-else-if="qrError" class="space-y-3">
            <p class="md-body-small text-md-error">{{ qrError }}</p>
            <button type="button" class="md-btn-tonal !h-9" @click="startQrCodeFlow">
              重试获取
            </button>
          </div>
          <template v-else-if="appStore.qrSession">
            <img
              v-if="appStore.qrSession.qrPngBase64"
              :src="`data:image/png;base64,${appStore.qrSession.qrPngBase64}`"
              alt="NTQQ QRCode"
              class="w-48 h-48 rounded-2xl bg-white p-2.5 shadow-[var(--md-elevation-1)]"
            />
            <div
              v-else-if="appStore.qrSession.qrSvg"
              class="w-48 h-48 rounded-2xl bg-white p-2.5 shadow-[var(--md-elevation-1)] overflow-hidden [&>svg]:w-full [&>svg]:h-full"
              v-html="appStore.qrSession.qrSvg"
            />
            <div class="md-label-large">
              <span v-if="appStore.qrSession.state === 'waiting_scan'">
                请使用手机 QQ 扫描上方二维码
              </span>
              <span
                v-else-if="appStore.qrSession.state === 'scanned'"
                class="text-md-primary"
              >
                已扫码，请在手机端点击确认登录
              </span>
              <span
                v-else-if="appStore.qrSession.state === 'expired'"
                class="text-md-error"
              >
                二维码已过期，请点击刷新
              </span>
              <span v-else class="text-md-error">
                {{ appStore.qrSession.error || appStore.qrSession.state }}
              </span>
            </div>
          </template>
        </div>

        <div class="flex items-center justify-end gap-2 pt-1">
          <button type="button" class="md-btn-text" @click="startQrCodeFlow">
            刷新二维码
          </button>
          <button type="button" class="md-btn-tonal" @click="showQrModal = false">
            关闭
          </button>
        </div>
      </div>
    </div>

    <!-- MD3 Extra-Large 28px Dialog: Sandbox Bot -->
    <div
      v-if="showSandboxModal"
      class="md-dialog-scrim"
      @click="showSandboxModal = false"
    >
      <div class="md-dialog space-y-5" @click.stop>
        <div class="space-y-1.5">
          <h3 class="md-headline-small">新建本地沙盒测试号</h3>
          <p class="md-body-medium text-md-on-surface-variant">
            沙盒实例内置测试好友（Alice / Bob）与测试群（888001），无需外网连接即可验证 OneBot v11 HTTP/WS、CQ 码与 SQLite 持久化。
          </p>
        </div>

        <div class="space-y-4">
          <label class="block space-y-1.5">
            <span class="md-label-large text-md-on-surface-variant">
              测试 QQ 号（留空自动分配）
            </span>
            <input
              v-model="sandboxUin"
              type="number"
              placeholder="例如 100861001"
              class="md-input tabular-nums"
            />
          </label>
          <label class="block space-y-1.5">
            <span class="md-label-large text-md-on-surface-variant">机器人昵称</span>
            <input
              v-model="sandboxNick"
              type="text"
              class="md-input"
            />
          </label>
        </div>

        <div class="flex items-center justify-end gap-2 pt-2">
          <button
            type="button"
            class="md-btn-text"
            @click="showSandboxModal = false"
          >
            取消
          </button>
          <button
            type="button"
            :disabled="sandboxLoading"
            class="md-btn-filled"
            @click="submitSandbox"
          >
            {{ sandboxLoading ? '创建中...' : '创建并上线' }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
