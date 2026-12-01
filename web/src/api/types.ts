export interface UiAppearance {
  mode: 'system' | 'light' | 'dark'
  accent: string
  pureBlack: boolean
  sidebarPinned: boolean
}

export interface QqGlobalSignSettings {
  signServerUrl: string
  hasSignServerToken: boolean
  signServerToken: string
  effectiveSignServerUrl: string
  effectiveSource: 'global' | 'env' | 'default'
  effectiveHasToken: boolean
  envSignServerUrl: string
  envHasToken: boolean
  defaultSignServerUrl: string
}

export interface TelegramGlobalSettings {
  apiId: number
  hasApiHash: boolean
  apiHash: string
  proxyUrl: string
  botApiBaseUrl: string
  effectiveApiId: number
  effectiveApiSource: 'instance' | 'global' | 'env' | 'default'
  effectiveHasApiHash: boolean
  effectiveProxyUrl: string
  effectiveProxySource: 'instance' | 'global' | 'env' | 'default'
  effectiveBotApiBaseUrl: string
  effectiveBotApiSource: 'instance' | 'global' | 'env' | 'default'
  envApiId: number
  envHasApiHash: boolean
  envProxyUrl: string
  envBotApiBaseUrl: string
  defaultBotApiBaseUrl: string
}

export interface GlobalSettingsResponse {
  qq: QqGlobalSignSettings
  telegram: TelegramGlobalSettings
  success?: boolean
  message?: string
}

export interface UpdateGlobalSettingsRequest {
  qq?: {
    signServerUrl: string
    signServerToken?: string
    clearSignServerToken?: boolean
  }
  telegram?: {
    apiId: number
    apiHash?: string
    clearApiHash?: boolean
    proxyUrl: string
    botApiBaseUrl: string
  }
}

export interface UpdateAccountRequest {
  nickname?: string
  autoConnect?: boolean
  settings?: Record<string, unknown>
  clearSignServerToken?: boolean
}

export interface AuthState {
  mustChangePassword: boolean
  totpEnabled: boolean
}

export interface PasswordRuleCheck {
  id: string
  label: string
  passed: boolean
}

export interface ProtocolFieldSpec {
  key: string
  label: string
  fieldType: 'text' | 'password' | 'number' | string
  required: boolean
  placeholder: string
  defaultValue: string
  help: string
}

export interface ProtocolDescriptor {
  id: string
  displayName: string
  summary: string
  implemented: boolean
  badge: string
  fields: ProtocolFieldSpec[]
}

export interface AccountSummary {
  botId: string
  nickname: string
  status: 'online' | 'offline' | 'error' | string
  protocol: string
  protocolName: string
  protocolImplemented: boolean
  autoConnect: boolean
  lastError?: string
  lastErrorAt?: number
  settings?: Record<string, unknown>
}

export interface AdapterRuntimeStatus {
  name: string
  kind: 'httpServers' | 'httpClients' | 'wsServers' | 'wsClients' | string
  status: 'ok' | 'warn' | 'down' | 'disabled' | string
  detail: string
  lastError?: string
  lastErrorAt?: number
}

export interface ConnectionSummary {
  botId: string
  nickname: string
  protocol: string
  adapters: AdapterRuntimeStatus[]
}

export interface HttpServerConfig {
  name: string
  enabled: boolean
  host: string
  port: number
  path: string
  enableWebSocket: boolean
  enableSse: boolean
  maxPayloadBytes: number
  accessToken: string
  messageFormat: 'array' | 'string'
  reportSelfMessage: boolean
}

export interface HttpClientConfig {
  name: string
  enabled: boolean
  url: string
  timeoutMs: number
  accessToken: string
  messageFormat: 'array' | 'string'
  reportSelfMessage: boolean
}

export interface WsServerConfig {
  name: string
  enabled: boolean
  host: string
  port: number
  path: string
  role: 'Universal' | 'Api' | 'Event'
  maxPayloadBytes: number
  accessToken: string
  messageFormat: 'array' | 'string'
  reportSelfMessage: boolean
}

export interface WsClientConfig {
  name: string
  enabled: boolean
  url: string
  role: 'Universal' | 'Api' | 'Event'
  reconnectIntervalMs: number
  maxPayloadBytes: number
  accessToken: string
  messageFormat: 'array' | 'string'
  reportSelfMessage: boolean
}

export interface OneBotConfig {
  networks: {
    httpServers: HttpServerConfig[]
    httpClients: HttpClientConfig[]
    wsServers: WsServerConfig[]
    wsClients: WsClientConfig[]
  }
  statusCommand: {
    enabled: boolean
    swallow: boolean
    cooldownSeconds: number
    trigger: string
  }
  historySync: {
    enabled: boolean
  }
}

export interface LogEntry {
  id: number
  time: string
  level: 'trace' | 'debug' | 'info' | 'warn' | 'error' | string
  bot_id?: string
  scope: string
  message: string
  line: string
}

export interface ActionParamMeta {
  name: string
  type: string
  required: boolean
  role?: string
  desc: string
}

export interface ActionMeta {
  name: string
  aliases: string[]
  category: string
  summary: string
  readOnly: boolean
  stream: boolean
  returns: string
  params: ActionParamMeta[]
}

export interface OneBotSegment {
  type: string
  data: Record<string, unknown>
}

export interface SystemSnapshot {
  hostname: string
  platform: string
  arch: string
  distro: string
  uptime: number
  processUptime: number
  cpu: {
    model: string
    cores: number
    loadAvg: [number, number, number]
    usagePercent: number
  }
  memory: {
    total: number
    used: number
    free: number
    usagePercent: number
  }
  runtime: {
    pid: number
    rssBytes: number
    rustVersion: string
  }
}

export interface StorageSnapshot {
  totals: {
    managedBytes: number
    accountDataBytes: number
    temporaryBytes: number
    logsBytes: number
  }
  accounts: Array<{
    botId: string
    nickname: string
    protocol: string
    online: boolean
    totalBytes: number
    messagesBytes: number
    mediaBytes: number
    reactionsBytes: number
    messageCount: number
  }>
}

export type QqSubProtocol = 'Linux' | 'MacOs' | 'Windows'

export interface QqQrStartRequest {
  botId?: number
  nickname?: string
  subProtocol?: QqSubProtocol | string
  signServerUrl?: string
  signServerToken?: string
  deviceName?: string
  useIpv6?: boolean
  autoConnect?: boolean
}

export interface QqQrStartResponse {
  success: boolean
  sessionId: string
  qrSvg: string
  qrUrl: string
  expiresIn: number
  message?: string
}

export type QqQrLoginState =
  | 'waitingForScan'
  | 'waitingForConfirm'
  | 'confirmed'
  | 'expired'
  | 'canceled'
  | 'error'

export interface QqQrPollResponse {
  success: boolean
  sessionId: string
  state: QqQrLoginState
  uin?: number
  nickname?: string
  message?: string
  account?: AccountSummary
}

export interface QqPasswordStartRequest {
  uin: number
  password: string
  nickname?: string
  subProtocol?: QqSubProtocol | string
  signServerUrl?: string
  signServerToken?: string
  deviceName?: string
  useIpv6?: boolean
  autoConnect?: boolean
}

export interface QqPasswordCaptchaRequest {
  ticket: string
  randStr: string
}

export type QqPasswordStepState =
  | 'online'
  | 'needCaptcha'
  | 'needNewDeviceQr'
  | 'waitingForConfirm'
  | 'expired'
  | 'failed'

export interface QqPasswordStepResponse {
  success: boolean
  sessionId?: string
  state: QqPasswordStepState
  captchaUrl?: string
  verifyUrl?: string
  qrSvg?: string
  message?: string
  account?: AccountSummary
}

