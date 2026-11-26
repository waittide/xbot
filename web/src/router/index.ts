import { createRouter, createWebHistory } from 'vue-router'
import { appStore } from '../stores/app'

import LoginView from '../views/LoginView.vue'
import OverviewView from '../views/OverviewView.vue'
import AccountsView from '../views/AccountsView.vue'
import ConfigView from '../views/ConfigView.vue'
import DebugView from '../views/DebugView.vue'
import SettingsView from '../views/SettingsView.vue'

export const router = createRouter({
  history: createWebHistory(),
  routes: [
    {
      path: '/login',
      name: 'login',
      component: LoginView,
      meta: { public: true, title: '登录' },
    },
    {
      path: '/',
      name: 'overview',
      component: OverviewView,
      meta: { title: '总览' },
    },
    {
      path: '/accounts',
      name: 'accounts',
      component: AccountsView,
      meta: { title: '实例' },
    },
    {
      path: '/config',
      name: 'config',
      component: ConfigView,
      meta: { title: '网关' },
    },
    {
      path: '/debug',
      name: 'debug',
      component: DebugView,
      meta: { title: '调试' },
    },
    {
      path: '/logs',
      redirect: { path: '/debug', query: { tab: 'logs' } },
    },
    {
      path: '/settings',
      name: 'settings',
      component: SettingsView,
      meta: { title: '设置' },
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
