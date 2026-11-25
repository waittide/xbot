import { createRouter, createWebHistory } from 'vue-router'
import { appStore } from '../stores/app'

import LoginView from '../views/LoginView.vue'
import OverviewView from '../views/OverviewView.vue'
import AccountsView from '../views/AccountsView.vue'
import ConfigView from '../views/ConfigView.vue'
import LogsView from '../views/LogsView.vue'
import DebugView from '../views/DebugView.vue'
import SettingsView from '../views/SettingsView.vue'

export const router = createRouter({
  history: createWebHistory(),
  routes: [
    {
      path: '/login',
      name: 'login',
      component: LoginView,
      meta: { public: true, title: '登录控制台', subtitle: '身份认证与会话保护' },
    },
    {
      path: '/',
      name: 'overview',
      component: OverviewView,
      meta: { title: '总览', subtitle: '服务运行状态、连接健康与系统资源' },
    },
    {
      path: '/accounts',
      name: 'accounts',
      component: AccountsView,
      meta: { title: '账号实例', subtitle: 'NTQQ 扫码接入、会话重连与沙盒联调' },
    },
    {
      path: '/config',
      name: 'config',
      component: ConfigView,
      meta: { title: '节点配置', subtitle: '按账号管理 OneBot v11 HTTP 与 WebSocket 适配器' },
    },
    {
      path: '/logs',
      name: 'logs',
      component: LogsView,
      meta: { title: '实时日志', subtitle: '协议帧、OneBot 调用与服务端追踪流' },
    },
    {
      path: '/debug',
      name: 'debug',
      component: DebugView,
      meta: { title: '调试控制台', subtitle: '动作测试台、消息构建器、实时抓包与 API 浏览器' },
    },
    {
      path: '/settings',
      name: 'settings',
      component: SettingsView,
      meta: { title: '系统设置', subtitle: '主题外观、账号安全、签名网关与存储管理' },
    },
  ],
})

router.beforeEach((to) => {
  if (!to.meta.public && !appStore.token) {
    return { name: 'login' }
  }
  if (to.name === 'login' && appStore.token) {
    return { name: 'overview' }
  }
  return true
})
