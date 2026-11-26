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
