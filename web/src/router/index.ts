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
      meta: { title: '总览', subtitle: 'XBot 网关运行状态、已注册协议与系统资源' },
    },
    {
      path: '/accounts',
      name: 'accounts',
      component: AccountsView,
      meta: { title: '机器人实例', subtitle: '基于 DDD 南向协议适配器管理多平台机器人会话' },
    },
    {
      path: '/config',
      name: 'config',
      component: ConfigView,
      meta: { title: 'OneBot 网关配置', subtitle: '按实例独立管理北向 HTTP / SSE / Webhook / WebSocket 节点' },
    },
    {
      path: '/logs',
      name: 'logs',
      component: LogsView,
      meta: { title: '实时日志', subtitle: '领域事件、OneBot 动作分发与服务端追踪流' },
    },
    {
      path: '/debug',
      name: 'debug',
      component: DebugView,
      meta: { title: '调试控制台', subtitle: '动作测试台、可视化消息构建器、实时抓包与 API 浏览器' },
    },
    {
      path: '/settings',
      name: 'settings',
      component: SettingsView,
      meta: { title: '系统设置', subtitle: 'Material You 外观、安全鉴权、协议架构与存储清理' },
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
