# public/

Vite 静态资源目录，文件会原样复制到 `dist/` 根目录。

- `tauri.svg`、`vite.svg`：脚手架遗留图标；确认无引用后可删除。
- 新增 favicon、robots.txt、第三方校验文件可放这里。

不要在这里放需要打包压缩的模块代码；业务资源放 `src/assets/`。
