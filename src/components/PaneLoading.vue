<script setup lang="ts">
import { NSpin } from 'naive-ui/es/spin/index'
</script>

<template>
  <!-- 异步页面第一次加载时的占位，保持与页面一致的浅色背景，避免白屏闪烁。 -->
  <div class="flex h-full items-center justify-center bg-[#f5f6f8]">
    <n-spin size="small" />
  </div>
</template>
