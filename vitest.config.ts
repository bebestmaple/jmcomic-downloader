import { defineConfig } from 'vitest/config'
import vue from '@vitejs/plugin-vue'
import vueJsx from '@vitejs/plugin-vue-jsx'

// 纯逻辑测试在 node 环境运行；组件交互测试文件顶部声明 @vitest-environment happy-dom。
export default defineConfig({
  plugins: [vue(), vueJsx()],
  define: {
    __APP_VERSION__: JSON.stringify('test'),
  },
  test: {
    include: ['src/**/*.test.ts'],
    environment: 'node',
  },
})
