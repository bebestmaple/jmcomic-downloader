# src/test/

仅测试使用的辅助模块，不参与生产构建与页面运行。

- `phosphorStub.ts`：`@phosphor-icons/vue` 的轻量图标桩，导出项目实际使用的全部图标名，渲染空占位 `<span>`。
- `vitest.config.ts` 通过 `resolve.alias` 把 `@phosphor-icons/vue` 指向本文件，避免每个组件测试加载 6MB 的整包图标（图形本身不参与交互断言）。
- 新增或删除源码中的 Phosphor 图标导入时，同步更新 `phosphorStub.ts` 的具名导出；如果测试需要断言真实 SVG 路径，不要用桩，应单独 mock 对应图标组件。
