import type { AdapterRuntimeStatus } from '../api/types'

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let val = bytes
  let idx = 0
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024
    idx += 1
  }
  return `${val.toFixed(idx === 0 ? 0 : 1)} ${units[idx]}`
}

export function formatDuration(sec: number): string {
  if (!sec || sec < 0) return '0s'
  const d = Math.floor(sec / 86400)
  const h = Math.floor((sec % 86400) / 3600)
  const m = Math.floor((sec % 3600) / 60)
  const s = Math.floor(sec % 60)
  if (d > 0) return `${d}d ${h}h`
  if (h > 0) return `${h}h ${m}m`
  if (m > 0) return `${m}m ${s}s`
  return `${s}s`
}

export function botStatusBadge(
  status: string,
  implemented = true,
): { label: string; cls: string; dotCls: string } {
  if (status === 'online') return { label: '在线', cls: 'md-badge-ok', dotCls: 'bg-md-ok' }
  if (status === 'error') return { label: '异常', cls: 'md-badge-error', dotCls: 'bg-md-error' }
  if (!implemented) return { label: '未实现', cls: 'md-badge-warn', dotCls: 'bg-md-warn' }
  return { label: '离线', cls: 'md-badge-neutral', dotCls: 'bg-md-outline' }
}

export function formatClockTime(unixMs?: number): string {
  if (!unixMs || !Number.isFinite(unixMs)) return ''
  return new Date(unixMs).toTimeString().slice(0, 8)
}

function pad2(n: number): string {
  return String(n).padStart(2, '0')
}

export function formatDateTime(unixMs?: number): string {
  if (!unixMs || !Number.isFinite(unixMs)) return ''
  const d = new Date(unixMs)
  return `${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`
}

export function formatFullDateTime(unixMs?: number): string {
  if (!unixMs || !Number.isFinite(unixMs)) return ''
  const d = new Date(unixMs)
  return `${d.getFullYear()}-${formatDateTime(unixMs)}`
}

export interface StatusBadgeMeta {
  label: string
  cls: string
  dotCls: string
  summary: string
}

const badge = (label: string, cls: string, dotCls: string, summary: string): StatusBadgeMeta => ({
  label,
  cls,
  dotCls,
  summary,
})

export function formatAdapterStatus(
  ad?: AdapterRuntimeStatus,
  localEnabled?: boolean,
): StatusBadgeMeta {
  if (!ad) {
    return badge('待保存生效', 'md-badge-neutral', 'bg-md-outline', '节点尚未保存，点击「保存重载」应用')
  }
  if (ad.status === 'disabled') {
    return localEnabled
      ? badge('待保存启动', 'md-badge-tonal', 'bg-md-primary', '已开启开关，点击「保存重载」启动连接')
      : badge('已停用', 'md-badge-neutral', 'bg-md-outline', '该网络节点当前已停用')
  }
  if (localEnabled === false) {
    return badge('运行中 · 待停用', 'md-badge-neutral', 'bg-md-outline', '已关闭开关，点击「保存重载」停止节点')
  }
  if (ad.status === 'ok') {
    if (ad.kind === 'wsClients') return badge('已连接', 'md-badge-ok', 'bg-md-ok', '反向 WS 握手成功，长连接保持中')
    if (ad.kind === 'httpClients') return badge('推送就绪', 'md-badge-ok', 'bg-md-ok', 'Webhook 已就绪（最近推送返回 HTTP 2xx）')
    return badge('监听中', 'md-badge-ok', 'bg-md-ok', `本地监听正常 (${ad.detail})`)
  }
  if (ad.status === 'warn') {
    if (ad.kind === 'wsClients') {
      const retry = ad.detail.startsWith('reconnecting') || Boolean(ad.lastError)
      return retry
        ? badge('断线重连中', 'md-badge-warn', 'bg-md-warn animate-pulse', '连接已断开，正在按重连间隔重试')
        : badge('正在连接...', 'md-badge-warn', 'bg-md-warn animate-pulse', '正在向远端发起 TCP / WebSocket 握手')
    }
    if (ad.kind === 'httpClients') {
      return badge('响应异常', 'md-badge-warn', 'bg-md-warn', '远端可达，但返回了非 2xx HTTP 状态码')
    }
    return badge('运行告警', 'md-badge-warn', 'bg-md-warn', ad.detail)
  }
  if (ad.kind === 'wsClients') return badge('连接失败', 'md-badge-error', 'bg-md-error', '无法连接远端 WS 服务，后台将持续重试')
  if (ad.kind === 'httpClients') return badge('推送失败', 'md-badge-error', 'bg-md-error', 'Webhook 请求失败（连接被拒或超时）')
  return badge('绑定失败', 'md-badge-error', 'bg-md-error', '本地端口绑定失败，请检查端口占用或地址')
}

const KNOWN_PROTOCOL_TAGS: Record<string, string> = {
  qq: 'QQ',
  discord: 'Discord',
  telegram: 'Telegram',
  wechat: 'WeChat',
  sandbox: 'Sandbox',
  feishu: 'Feishu',
  lark: 'Lark',
  slack: 'Slack',
  kook: 'KOOK',
}

export function formatProtocolTag(protocol: string, protocolName?: string): string {
  const key = protocol.trim().toLowerCase()
  if (KNOWN_PROTOCOL_TAGS[key]) return KNOWN_PROTOCOL_TAGS[key]
  const shortName = protocolName?.split(/[（(\s]/)[0]?.trim()
  if (shortName) return shortName
  if (!key) return 'Bot'
  return key.length <= 3 ? key.toUpperCase() : key[0]!.toUpperCase() + key.slice(1)
}

export function formatBotOptionLabel(acc: {
  botId: string
  nickname: string
  protocol: string
  protocolName?: string
}): string {
  return `[${formatProtocolTag(acc.protocol, acc.protocolName)}] ${acc.nickname} (#${acc.botId})`
}
