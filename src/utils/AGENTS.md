# src/utils/

前端通用纯函数工具目录，存放容量格式化与章节阅读来源判定、页清单缓存等复用逻辑。

- `formatBytes.ts`：把字节数格式化为 B/KB/MB/GB/TB 文本；负数、NaN 归一为 `0 B`，小于 10 的数值保留一位小数。
- `formatBytes.test.ts`：Vitest 边界用例，覆盖 0、负数、NaN、各容量单位和超出 TB 的情况。
- `chapter.ts`：`isChapterLocallyReadable` 判定本地是否可读；`fetchChapterPages` 按来源选择本地/在线阅读接口、传递可选 `AbortSignal` 且单次请求 20 秒超时，并缓存成功且非空的页清单 5 分钟（最多 12 章，区分本地/在线来源）；`clearChapterPagesCache` 供测试清空缓存。
- `chapter.test.ts`：覆盖来源判定、在线/本地选择、页清单缓存与过期、来源变化和取消请求。

新增通用工具函数时放在本目录并补对应 `*.test.ts`；组件内只保留与该组件强相关的格式化逻辑。
