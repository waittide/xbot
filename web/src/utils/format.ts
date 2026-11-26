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
  if (status === 'online') {
    return { label: '在线', cls: 'md-badge-ok', dotCls: 'bg-md-ok' }
  }
  if (status === 'error') {
    return { label: '异常', cls: 'md-badge-error', dotCls: 'bg-md-error' }
  }
  if (!implemented) {
    return { label: '未实现', cls: 'md-badge-warn', dotCls: 'bg-md-warn' }
  }
  return { label: '离线', cls: 'md-badge-neutral', dotCls: 'bg-md-outline' }
}

export function adapterBadgeClass(status: string): string {
  switch (status) {
    case 'ok':
      return 'md-badge-ok'
    case 'warn':
      return 'md-badge-warn'
    case 'disabled':
      return 'md-badge-neutral'
    default:
      return 'md-badge-error'
  }
}

export function formatAdapterKindLabel(kind: string): string {
  switch (kind) {
    case 'httpServers':
      return 'HTTP 服务端'
    case 'httpClients':
      return 'Webhook'
    case 'wsServers':
      return '正向 WS'
    case 'wsClients':
      return '反向 WS'
    default:
      return kind
  }
}

export function formatClockTime(unixMs?: number): string {
  if (!unixMs || !Number.isFinite(unixMs)) return ''
  return new Date(unixMs).toTimeString().slice(0, 8)
}

export function formatAdapterStatus(
  ad?: AdapterRuntimeStatus,
  localEnabled?: boolean,
): {
  label: string
  cls: string
  dotCls: string
  summary: string
} {
  if (!ad) {
    return {
      label: '待保存生效',
      cls: 'md-badge-neutral',
      dotCls: 'bg-md-outline',
      summary: '节点尚未保存生效，点击右上角「保存重载」应用',
    }
  }

  if (ad.status === 'disabled') {
    if (localEnabled === true) {
      return {
        label: '待保存启动',
        cls: 'md-badge-tonal',
        dotCls: 'bg-md-primary',
        summary: '已开启开关，点击右上角「保存重载」后启动连接',
      }
    }
    return {
      label: '已停用',
      cls: 'md-badge-neutral',
      dotCls: 'bg-md-outline',
      summary: '该网络节点当前已停用',
    }
  }

  if (localEnabled === false) {
    return {
      label: '运行中 · 待停用',
      cls: 'md-badge-neutral',
      dotCls: 'bg-md-outline',
      summary: '已关闭开关，点击右上角「保存重载」后停止该节点',
    }
  }

  if (ad.status === 'ok') {
    if (ad.kind === 'wsClients') {
      return {
        label: '已连接',
        cls: 'md-badge-ok',
        dotCls: 'bg-md-ok',
        summary: '反向 WebSocket 握手成功，长连接保持中',
      }
    }
    if (ad.kind === 'httpClients') {
      return {
        label: '推送就绪',
        cls: 'md-badge-ok',
        dotCls: 'bg-md-ok',
        summary: 'Webhook 已就绪（最近推送返回 HTTP 2xx）',
      }
    }
    return {
      label: '监听中',
      cls: 'md-badge-ok',
      dotCls: 'bg-md-ok',
      summary: `本地监听正常 (${ad.detail})`,
    }
  }

  if (ad.status === 'warn') {
    if (ad.kind === 'wsClients') {
      const reconnecting = ad.detail.startsWith('reconnecting') || Boolean(ad.lastError)
      return reconnecting
        ? {
            label: '断线重连中',
            cls: 'md-badge-warn',
            dotCls: 'bg-md-warn animate-pulse',
            summary: '连接已断开，正在按重连间隔自动重试',
          }
        : {
            label: '正在连接...',
            cls: 'md-badge-warn',
            dotCls: 'bg-md-warn animate-pulse',
            summary: '正在向远端发起 TCP / WebSocket 握手',
          }
    }
    if (ad.kind === 'httpClients') {
      return {
        label: '响应异常',
        cls: 'md-badge-warn',
        dotCls: 'bg-md-warn',
        summary: '远端可达，但返回了非 2xx HTTP 状态码',
      }
    }
    return {
      label: '运行告警',
      cls: 'md-badge-warn',
      dotCls: 'bg-md-warn',
      summary: ad.detail,
    }
  }

  if (ad.kind === 'wsClients') {
    return {
      label: '连接失败',
      cls: 'md-badge-error',
      dotCls: 'bg-md-error',
      summary: '无法连接远端 WebSocket 服务，后台将按重连间隔继续重试',
    }
  }
  if (ad.kind === 'httpClients') {
    return {
      label: '推送失败',
      cls: 'md-badge-error',
      dotCls: 'bg-md-error',
      summary: 'Webhook 推送请求失败（连接被拒或超时）',
    }
  }
  return {
    label: '绑定失败',
    cls: 'md-badge-error',
    dotCls: 'bg-md-error',
    summary: '本地端口绑定失败，请检查端口占用或监听地址',
  }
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
  if (KNOWN_PROTOCOL_TAGS[key]) {
    return KNOWN_PROTOCOL_TAGS[key]
  }
  if (protocolName) {
    const shortName = protocolName.split(/[（(\s]/)[0]?.trim()
    if (shortName) return shortName
  }
  if (!key) return 'Bot'
  return key.length <= 3
    ? key.toUpperCase()
    : key.charAt(0).toUpperCase() + key.slice(1)
}

export function formatBotOptionLabel(acc: {
  botId: string
  nickname: string
  protocol: string
  protocolName?: string
}): string {
  const tag = formatProtocolTag(acc.protocol, acc.protocolName)
  return `[${tag}] ${acc.nickname} (#${acc.botId})`
}
