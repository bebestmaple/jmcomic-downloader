import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vitest/config'
import vue from '@vitejs/plugin-vue'
import vueJsx from '@vitejs/plugin-vue-jsx'

// 纯逻辑测试在 node 环境运行；组件交互测试文件顶部声明 @vitest-environment happy-dom。
// 源码统一从 naive-ui 各组件深层入口导入，避免桶入口在 Vitest 中展开整库导致集分钟级耗时。
export default defineConfig({
  plugins: [vue(), vueJsx()],
  resolve: {
    alias: {
      // 组件测试只验证交互，不验证 SVG 路径，用轻量桩替换整包图标避免测试收集阶段耗时过长。
      '@phosphor-icons/vue': fileURLToPath(new URL('./src/test/phosphorStub.ts', import.meta.url)),
    },
  },
  define: {
    __APP_VERSION__: JSON.stringify('test'),
  },
  test: {
    include: ['src/**/*.test.ts'],
    environment: 'node',
    // Naive UI 依赖的部分包仍是 CommonJS/混合 ESM，需要交给 Vite 转换以正确解析命名导出；
    // 配合源码按组件深层导入，只转换实际用到的组件而非整个组件库。
    server: {
      deps: {
        inline: ['naive-ui', 'vueuc', 'vooks', 'seemly', 'css-render', '@css-render/vue3-ssr', 'evtd', 'treemate', '@juggle/resize-observer'],
      },
    },
  },
})
