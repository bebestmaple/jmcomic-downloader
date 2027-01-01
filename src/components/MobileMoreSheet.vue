<template>
  <n-drawer v-model:show="showing" placement="bottom" height="min(82dvh, 460px)" :trap-focus="false">
    <n-drawer-content body-content-style="padding: 0;" :native-scrollbar="true">
      <div class="flex h-full flex-col bg-white pb-[env(safe-area-inset-bottom)]">
        <div class="flex items-center justify-between px-4 pb-2 pt-4">
          <span class="text-[13px] font-700 text-[#162033]">更多</span>
          <button
            type="button"
            class="rounded-full border-0 bg-[#f4f6f9] px-3 py-1.5 text-[12px] font-500 text-[#5b6577]"
            @click="showing = false">
            关闭
          </button>
        </div>

        <div class="grid grid-cols-3 gap-2 px-4">
          <button
            v-for="item in secondaryItems"
            :key="item.name"
            type="button"
            class="flex flex-col items-center gap-2 rounded-2xl border border-[#eef1f5] bg-[#fbfcfd] px-2 py-3.5 transition active:bg-[#fff7f0]"
            :class="props.currentTab === item.name ? 'border-[#fed7aa] bg-[#fff7f0]' : ''"
            @click="choose(item.name)">
            <span class="relative">
              <component
                :is="item.icon"
                :size="22"
                :class="props.currentTab === item.name ? 'text-[#f97316]' : 'text-[#64748b]'" />
              <span
                v-if="item.name === 'progress' && props.activeTaskCount > 0"
                class="absolute -right-2 -top-1 min-w-4 rounded-full bg-[#f97316] px-1 text-center text-[10px] font-700 leading-4 text-white">
                {{ props.activeTaskCount > 99 ? '99+' : props.activeTaskCount }}
              </span>
            </span>
            <span class="text-[12px] font-500 text-[#334155]">{{ item.label }}</span>
          </button>
        </div>

        <div v-if="props.pickedComicName !== undefined" class="mt-3 px-4">
          <div class="mb-1.5 text-[11px] font-600 text-[#9aa4b2]">当前漫画</div>
          <button
            type="button"
            class="flex w-full items-center gap-3 rounded-xl border border-[#eef1f5] bg-[#fbfcfd] p-2 text-left active:bg-[#fff7f0]"
            @click="choose('chapter')">
            <img
              v-if="props.pickedComicId !== undefined"
              :src="`https://cdn-msp2.jmapiproxy2.cc/media/albums/${props.pickedComicId}_3x4.jpg`"
              alt=""
              class="h-11 w-8 shrink-0 rounded-md bg-[#f1f5f9] object-cover"
              loading="lazy"
              decoding="async" />
            <span class="line-clamp-2 min-w-0 flex-1 text-[12px] font-600 leading-5 text-[#334155]">
              {{ props.pickedComicName }}
            </span>
          </button>
        </div>

        <div class="mt-3 flex flex-col gap-1 px-4">
          <button
            v-for="action in actions"
            :key="action.key"
            type="button"
            class="flex h-11 items-center gap-3 rounded-xl border-0 bg-transparent px-2 text-left text-[13px] font-500 text-[#334155] active:bg-[#f7f9fb]"
            @click="runAction(action.key)">
            <component :is="action.icon" :size="18" class="shrink-0 text-[#94a3b8]" />
            {{ action.label }}
          </button>
          <button
            type="button"
            class="flex h-11 items-center gap-3 rounded-xl border-0 bg-transparent px-2 text-left text-[13px] font-500 text-[#dc2626] active:bg-[#fef2f2]"
            @click="emit('logout')">
            <PhSignOut :size="18" class="shrink-0" />
            退出登录
          </button>
        </div>
      </div>
    </n-drawer-content>
  </n-drawer>
</template>

<script setup lang="ts">
import { NDrawer, NDrawerContent } from 'naive-ui/es/drawer/index'
import { PhGearSix, PhInfo, PhSignOut, PhScroll } from '@phosphor-icons/vue'
import type { CurrentTabName } from '../types.ts'
import { MOBILE_SECONDARY_ITEMS } from './navItems.ts'

const props = withDefaults(
  defineProps<{
    currentTab: CurrentTabName
    pickedComicName?: string
    pickedComicId?: number
    activeTaskCount?: number
  }>(),
  { pickedComicName: undefined, pickedComicId: undefined, activeTaskCount: 0 },
)

const emit = defineEmits<{
  select: [tab: CurrentTabName]
  settings: []
  logs: []
  about: []
  logout: []
}>()

const showing = defineModel<boolean>('showing', { required: true })

const secondaryItems = MOBILE_SECONDARY_ITEMS

/** 面板里的通用操作，与右上角账号菜单保持一致。 */
const actions = [
  { key: 'settings' as const, label: '设置', icon: PhGearSix },
  { key: 'logs' as const, label: '运行日志', icon: PhScroll },
  { key: 'about' as const, label: '关于', icon: PhInfo },
]

/** 区分具体操作再逐个派发，避免把联合类型直接传给 emit 导致类型推断失败。 */
function runAction(key: 'settings' | 'logs' | 'about') {
  if (key === 'settings') {
    emit('settings')
    return
  }
  if (key === 'logs') {
    emit('logs')
    return
  }
  emit('about')
}

/** 选择页面后收起面板，避免遮挡目标页面。 */
function choose(tab: CurrentTabName) {
  showing.value = false
  emit('select', tab)
}
</script>
