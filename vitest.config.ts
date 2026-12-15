import { defineConfig } from 'vitest/config'

// 纯逻辑测试不加载 Vue/UnoCSS 插件，避免启动时扫描整个前端依赖。
export default defineConfig({
  test: {
    include: ['src/**/*.test.ts'],
    environment: 'node',
  },
})