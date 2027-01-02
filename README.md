# 📚 禁漫天堂下载器（Web 自托管版）

基于 Rust/Axum 与 Vue 3 的单用户 Web 版漫画下载器，面向 NAS 或个人服务器部署。浏览器访问，不再需要桌面客户端。

> 本分支为 Web 改造版本。下载内容仅用于个人备份，请遵守当地法律与网站条款。

> AI 编码助手请先读根目录 [`AGENTS.md`](AGENTS.md)；每个源码目录下都有同名的目录说明，包含职责、关键文件、数据流和修改约束。

## 功能

- 漫画搜索、书架续读、收藏夹、每周必看、章节下载与本地库存扫描；本地库存支持按章节或整本删除（含批量和释放空间统计，已导出文件不受影响），支持完整性体检并在章节卡片直接重新下载缺页/损坏/空目录章节
- 响应式 Web 界面：手机/平板/桌面共用一套页面；手机用底部标签栏 + “更多”面板，平板用图标侧栏，桌面用完整侧栏，工具栏和卡片网格按 320px 起的可用宽度自动调整；阅读器支持触摸点击分区、滑动翻页和安全区适配，页面按需挂载以减少常驻内存
- 浏览器地址栏路由化：搜索/推荐/书架/收藏/每周/库存/任务页的筛选与分页、漫画详情、阅读器章节与页码都写入 URL 并支持刷新、前进和后退恢复，任意页面刷新不再回到首页
- 多线程下载、失败重试、暂停/恢复，服务重启后自动续跑未完成任务；未完成任务展示失败原因，支持单条与批量显式重试，移动端可通过“多选”勾选任务后批量继续/暂停/重试/删除
- 服务重启后使用已保存的 JM 账号自动恢复登录，后台任务不用等浏览器打开页面
- CBZ/PDF 导出，导出完成后可直接从浏览器下载文件或整个目录 ZIP；导出中心展示服务端持久化历史和实时进度（同一漫画/格式自动去重，刷新或 SSE 重连后恢复），支持删除历史记录并同步清理导出目录内产物
- 本地库存与未下载章节在线阅读：已下载/已导出章节读取目录或归档，未下载章节在章节列表点“在线读”即可边看边下，已读页面会自动保存到下载目录并在整章读完后转为正式已下载章节（不创建下载任务），前端会自动同步漫画详情、列表下载状态、库存与书架；支持本地/在线章节连续切换、翻页/纵向滚动（Webtoon）、单双页、RTL、适应屏幕/宽度/高度/原始尺寸、缩放、全屏、键盘与触摸翻页；章节列表显示已读/读到第几页进度标记、支持“只看未读完”筛选，漫画详情顶部优先续读最近未读完章节；阅读进度串行保存并在页面隐藏/刷新/浏览器后退时补交，在线续读记录同样进入书架“继续阅读”
- 存储占用概览展示各目录占用和下载目录所在磁盘余量，可用空间低于 10% 或 5 GiB 时预警；统计结果缓存 60 秒，清理缓存或删除漫画后立即刷新
- 自动定时备份（默认关闭，可设置间隔与保留份数；启用或调整策略后即时触发、并发单飞不重复生成）、随时下载完整备份，设置页可查看并下载 `data/backups/` 中的自动备份与恢复前快照；使用 `restore-backup` 恢复前自动生成并保留最近 5 份 `pre-restore-*.zip` 快照
- SSE 实时推送下载/导出进度与日志，日志可在线查看最近 5000 行（可按需调整行数）或下载原始文件；`/api/v1/events` 每条连接首帧发送 `event: resync`（`connected`）供前端断线重连后重新拉取任务、导出历史与图书库状态
- 单管理员登录，密码使用 Argon2id 哈希，Session 只保存 Token 哈希；账号菜单和设置页都可退出登录，设置页可直接修改密码，其他设备登录立即失效
- JM 账号密码只在登录时勾选“记住我”才写入数据库，并使用 AES-256-GCM 加密；普通配置保存不会覆盖，清除后需重新登录
- 配置、用户、会话、任务持久化到 SQLite；漫画元数据继续使用现有 `元数据.json`；设置页修改只在配置确有变化时防抖自动保存，刷新页面不会重复写入
- 日志默认输出到 Docker stdout，可选文件日志与按天轮转

## 快速开始

完整步骤、权限处理、升级回滚、备份恢复和故障排查见 **[部署手册](docs/deploy.md)**。这里只给最短路径。

### 1. 准备目录

```bash
mkdir -p ./data
```

不需要手动 chown：容器入口会按 `PUID/PGID`（默认 `1000:1000`）自动修正 `/data` 属主，再降权运行服务。要换用户就改 `.env` 的 `PUID/PGID`。

### 2. 配置管理员

复制环境变量示例并修改：

```bash
cp .env.example .env
```

首次启动且数据库中没有管理员时，`ADMIN_USERNAME` 和 `ADMIN_PASSWORD` 必须提供，否则服务会直接退出。创建成功后这两个变量会被忽略，可以从 `.env` 删除。

### 3. 启动

```bash
docker compose up -d
```

打开 `http://服务器IP:9063`，使用管理员账号登录。端口可通过 `.env` 中的 `PORT` 修改，例如 `PORT=8080`。

`docker-compose.yml` 给容器自身的 `json-file` 日志设置了 10MB × 3 轮转，避免 Docker 日志无限增长；应用内的文件日志仍按设置页的保留天数轮转。

默认使用 GHCR 上的预构建镜像：

```bash
docker pull ghcr.io/bebestmaple/jmcomic-downloader:latest
```

| 标签 | 来源 |
| --- | --- |
| `latest`、`1.2.3`、`1.2` | 推送 `v*` 标签时的正式版本 |
| `reader` | `reader` 分支最新提交 |
| `sha-a1b2c3d` | 单个提交，用于精确回滚 |

镜像默认只构建 `linux/amd64`（降低低配 Runner 的构建时间）；需要 `arm64` 时可在 Actions 手动触发 `Publish Docker Image` 并把 `platforms` 填为 `linux/amd64,linux/arm64`，或本地构建。包还是私有时需要先 `docker login ghcr.io`，或把包可见性改成 Public，详细步骤见部署手册。

大陆访问 GHCR 较慢时，可以设置 `JMCOMIC_IMAGE` 指向自己的镜像仓库，或直接本地构建：

```bash
docker compose -f docker-compose.yml -f docker-compose.build.yml up -d --build
```

本地构建默认使用大陆可访问的源：DaoCloud 基础镜像、清华 APT、npmmirror、rsproxy。海外或 GitHub Actions 构建时通过变量切回官方源：

```bash
export DOCKER_REGISTRY=docker.io
export APT_MIRROR=deb.debian.org
export NPM_REGISTRY=https://registry.npmjs.org
export CARGO_MIRROR=
docker compose -f docker-compose.yml -f docker-compose.build.yml up -d --build
```

Dockerfile 使用 BuildKit 缓存 Cargo 依赖和 pnpm 包；需要 Docker 23+（默认启用 BuildKit）。多架构构建时前端只构建一次，Rust target 缓存按架构隔离。GitHub Actions 的 `CI` 工作流只验证构建，`Publish Docker Image` 工作流在 `CI` 成功后负责推送到 GHCR（PR 触发的 CI 不发布）：`main` / `reader` 分支发布分支标签和 sha 标签，`v*` 标签推送发布正式版本与 `latest`；默认仅 `linux/amd64`，可手动触发指定 `platforms` 追加 `linux/arm64`。

### 4. 数据目录

| 路径 | 用途 |
| --- | --- |
| `/data/downloads` | 漫画下载目录，可通过 `DOWNLOAD_DIR` 修改 |
| `/data/exports` | CBZ/PDF 导出目录，可通过 `EXPORT_DIR` 修改 |
| `/data/tmp` | 临时文件，可通过 `TEMP_DIR` 修改 |
| `/data/logs` | 文件日志，可通过 `LOG_DIR` 修改 |
| `/data/db/jmcomic.db` | SQLite 数据库，可通过 `DB_PATH` 修改 |
| `/data/secrets/jm.key` | 配置加密密钥，请与数据库一起备份 |

旧桌面版的下载目录可以直接挂载为 `/data/downloads`，服务会通过 `元数据.json` / `章节元数据.json` 扫描并识别已有漫画，无需迁移数据库。章节只有在目录里至少有一张非空的受支持图片（jpg/jpeg/png/webp/gif/avif/bmp，当前层普通文件）时才算已下载可读；空目录或仅剩元数据的章节不会被误判为已下载，可重新勾选下载，已导出的 CBZ/PDF 标记会保留用于归档阅读。

## 阅读器

本地库存卡片、漫画详情页和章节下载列表都可以直接进入阅读器。已下载章节读取章节目录或已导出的 CBZ/ZIP；未下载章节在列表中点击“在线读”，由服务端同源代取上游章节图片并还原打散分块，不创建下载任务、不会提前进入正式库存（已读页面写入下载目录中的隐藏暂存目录，整章齐全后才转正式章节）：

- 阅读模式支持单页翻页和 Webtoon 纵向滚动；翻页模式可切换单页/双页、从左到右/从右到左，以及适应屏幕、宽度、高度和原始尺寸。
- 手机和平板自动使用全屏阅读：上下工具栏变成浮层，点击画面中间可显示或隐藏；手机底部设置面板可滚动，平板和桌面显示在右上角。
- 点击分区默认是“左侧边缘上一话、左区上一页、中间唤出菜单、右区下一页、右侧边缘下一话”；不想用边缘切章时可在阅读设置中关闭，只保留左右翻页和中间菜单。RTL 只交换翻页方向，切章方向保持物理左右。
- 移动端支持左右滑动翻页；滑动后的补发 click 会被抑制，避免误触点击分区。键盘方向键、PageUp/PageDown、空格、F 全屏、Esc 退出在桌面端可用。阅读设置保存在浏览器本地，阅读进度保存在 SQLite；漫画详情章节列表显示“已读”或“x/y 页”标记，顶部按钮优先“继续阅读”最近未读完的本地章节，也可只筛选未读完章节。阅读器章节与页码同步写入 `/reader/<comicId>/<chapterId>?page=N`，刷新后恢复到同一页；关闭阅读器优先通过浏览器历史回到原列表筛选状态。
- 阅读进度写入按页面串行排队，排队期间只保留最新快照；页面隐藏/刷新时用 keepalive 尽力提交，浏览器后退清空会话后卸载阅读器时用最近快照补交防抖中的进度，避免退出丢页。
- Webtoon 默认向后预取 8 页，可在阅读设置中调整为 0–20，设为 0 可关闭；翻页模式固定左右各 2 页。预取窗口随滚动移动，离开窗口的请求会立即中止，避免低配设备被无效请求占用带宽和内存；同时 Webtoon 仅挂载当前页附近窗口的图片节点（当前页前 2 页、后取预取页数且至少 2 页），其余页仅保留比例占位，长章节不会一次挂载整章图片。低配设备（2 核或 2GB 内存以下）首次打开时默认使用 4 页，用户可在设置中手动调整。
- 预取图片最多同时加载 2 张并按离当前页由近到远排队，窗口变化、切章或退出阅读器时取消跑远和过期请求，避免预读占满共享上游并发拖慢当前页；成功获取的章节页清单会在前端缓存 5 分钟（最多 12 章，本地/在线来源分开），短时间来回切章无需重复请求。
- 距离章末还剩 4 页时开始低优先级预取下一话的页面清单和前几张图片（常规 3 张、低配 2 张），切到下一话时直接复用清单；切章或退出会取消尚未完成的清单预取。书架在线续读会复用已缓存的漫画详情，减少重复拉取。章节清单请求超过 20 秒会中止并提示超时；切换章节时保留上一章页面作为加载遮罩背景，失败后“重试本章”会回到失败时请求的章节与页码。单页加载失败时只重试当前页，不重新加载整章；Webtoon 会按图片真实比例回填页面高度（比例缓存在浏览器本地，最多 1200 条），减少长图滚动时的滚动条跳动。
- 在线章节的已读页面由服务端保存到 `<DOWNLOAD_DIR>/<漫画名>/.在线阅读中-<章节目录名>-<清单指纹>/`，未读完整章前暂存目录不带元数据、不会出现在库存；整章页面齐全后当前图片请求立即返回，后台任务自动原子转为正式章节目录并写入漫画/章节元数据，服务端广播 `online-chapter-finalized-event`，前端自动同步漫画详情/搜索/收藏/每周/库存/书架状态，之后可直接离线阅读并出现在库存。同一张图片的并发请求只回源上游一次，已读页通过异步元数据检查命中磁盘并用固定 64KB 缓冲流式读取，不把整页图片读入内存；章节已保存页集合增量维护，避免每页重复扫描目录；章节清单缓存键包含漫画与章节 ID；登录、清凭据或保存配置只清空章节清单与上游响应缓存，不会删除已保存页面；超期未续读的暂存目录由维护任务按孤儿临时目录清理。
- 页面图片按需流式读取，支持 Range、ETag 和版本化 URL；版本匹配时返回 `private, max-age=31536000, immutable`，浏览器可以长期缓存，文件更新后 URL 自动变化。
- 阅读器优先读取已下载的章节目录；目录不存在或没有图片时，自动回退到 `EXPORT_DIR` 中同章节的 CBZ/ZIP；未下载章节自动走在线阅读接口。漫画详情页顶部“开始阅读”优先打开本地已下载章节，本地没有章节时直接从第一话在线阅读。归档页面清单直接读 ZIP 中央目录，跳过 `ComicInfo.xml`、目录项和加密项，按归档内路径的自然顺序排序（`2.jpg` 在 `10.jpg` 前，`第2卷` 在 `第10卷` 前，章节目录同样适用）；单页按需流式解压到 `DATA_DIR/cache/reader-images`，之后复用同一套 Range、ETag 和转码缓存，前端会在底栏显示“归档”标记。
- 归档解压限制单页 256MB、单归档 1 万条目，并按 CPU 核数限制并发；缓存键包含归档 mtime、大小、条目下标、CRC 和文件名，归档被替换后不会串页。
- 接口只接受漫画/章节 ID，章节目录和封面会校验必须位于 `DOWNLOAD_DIR` 内，归档会校验位于 `DOWNLOAD_DIR` 或 `EXPORT_DIR` 内，并跳过符号链接文件。
- 在线阅读接口为 `GET /api/v1/online/comics/{comic_id}/chapters/{chapter_id}/pages`（清单）与 `GET .../pages/{page}?v=...`（图片代理）。图片 URL 带版本号，条件请求 `If-None-Match` 命中直接返回 304 且不访问上游；章节清单在服务端缓存 10 分钟（最多 64 章、并发单飞），漫画详情同时缓存 10 分钟（最多 32 本，并与章节清单并行加载），上游图片拉取并发上限 4，还原分块与下载器共用同一套逻辑；已读页保存到下载目录的隐藏暂存目录，整章齐全后转正式章节，服务端不常驻图片内存。
- 本地封面支持 `?w=320` 缩略图，按原图宽高比缩放并缓存到 `DATA_DIR/cache/reader-images`；源图不比目标宽时直接返回原图。缩略图与阅读转码共用 TTL 和容量清理策略。

继续阅读按游标分页返回（`items`/`hasMore`/`nextCursor`），并在返回前用真实文件确认章节仍可读（目录里有图片或归档仍存在），归档被移动或删除后不会再出现在列表里。在线阅读进度会同时记录漫画名称和章节标题，本地没有可读文件时仍会作为在线续读条目出现在书架；点击后自动拉取上游漫画详情并从上次页码继续。

导出文件按章节下载目录名命名。用户后来改过 `DIR_FMT` 或目录名规范化时，按当前配置反推的路径会落空；这时会在该漫画的导出目录里做一次最大 4 层、30 秒缓存的有界扫描，按章节 ID、旧目录名、当前配置还原名和章节标题（含简繁两种写法）匹配同名 CBZ/ZIP。扫描只覆盖导出目录，不会越出 `DOWNLOAD_DIR` / `EXPORT_DIR`。

单本本地漫画为 `GET /api/v1/library/comics/{id}`，书架续读直接取这一本，不扫描整个库存。阅读进度接口为 `GET/PUT /api/v1/reading/progress`，继续阅读为 `GET /api/v1/reading/continue?limit=50`，下一页把响应里的 `nextCursor` 原样传回；单页最多 100 本，书架默认每页 50 本，点击页面底部的“加载更多”继续取下一页。游标基于 `(updated_at, comic_id)`，阅读进度在两页之间更新也不会漏项。

本地库存列表接口 `GET /api/v1/downloaded` 使用服务端缓存（TTL 跟随 `dir_scan_cache_ttl_sec`，默认 60 秒）：缓存过期或失效时立即返回旧列表并设置响应头 `x-inventory-stale: 1`，后台单飞刷新完成后前端自动重拉；创建任务、删除漫画、保存扫描配置以及下载/导出完成事件都会触发失效，因此重复进入库存页无需每次等待整库扫描。

本地库存删除接口：`DELETE /api/v1/library/comics/{id}` 删除整本下载目录，`DELETE /api/v1/library/comics/{id}/chapters/{chapter_id}` 删除单章下载目录，返回 `freedBytes`/`freedFiles`。存在排队中、下载中或暂停任务时返回 409 `download_in_progress`；路径会校验必须位于下载目录内。删除后同步清理该章节/整本的阅读进度、阅读缓存和封面缩略图缓存，只删除 `downloads/` 中的原图目录，不影响已经导出的 PDF/CBZ。

库存完整性检查接口为 `GET /api/v1/library/comics/{id}/integrity`：扫描章节目录（包含空目录和仅剩元数据的残留目录）并合并元数据章节，检查目录章节以及导出目录中的 CBZ/ZIP 归档章节；目录章节检查空目录、0 字节或无法解码图片与页码缺口，归档章节检查无法解析、归档内图片损坏或页码缺口，目录为空但同章节归档可读时不误报（最多列出前 5 个损坏文件、前 10 个缺失页码），返回 `checkedChapters`（目录或归档章节数）与 `issues`；前端章节下载面板可执行检查并在异常章节卡片上直接“重新下载”（已下载章节会先删除本地文件再创建下载任务）。

其他新增接口：`GET /api/v1/exports` 返回最近 50 条持久化导出记录，`DELETE /api/v1/exports/{id}` 删除已结束的导出记录（排队/运行中返回 409 `export_in_progress`，记录关联的产物位于导出目录内时一并删除文件或目录，路径越界返回 403），导出完成时记录实际产物路径供导出中心展示和下载；`GET /api/v1/reading/progress/comic?comicId={id}` 按章节批量返回当前用户该漫画的阅读进度；`GET /api/v1/admin/backups` 列出 `data/backups/` 中的自动备份与恢复前快照，`GET /api/v1/admin/backups/{name}` 校验文件名仅限受支持前缀且位于备份目录内后流式下载并写审计。

阅读图片转码默认关闭，开启后由服务端根据浏览器 `Accept` 选择格式，并在 `DATA_DIR/cache/reader-images` 缓存转换结果：

- `readerImageTranscodeEnabled`：是否在阅读时转码，默认 `false`。
- `readerImageTranscodeFormat`：`Auto`、`Jpeg`、`Webp`、`Png`，默认 `Auto`。Auto 对 PNG/GIF/BMP 优先无损 WebP，其他优先 JPEG。
- `readerImageQuality`：JPEG 质量，1–100，默认 82。
- `readerImageMaxPixelsMegapixels`：允许转码的最大像素数，默认 48MP；超过时直接返回原图，避免解码前占满内存。
- `readerImageCacheTtlHours`：缓存保留时间，默认 24 小时，最小 1 小时。
- `readerImageCacheMaxMb`：缓存容量上限，默认 512MB，`0` 表示不限制；超限按最久未访问淘汰。

转码是 CPU 和内存密集型操作，默认关闭；开启后并发按可用核心数的一半限制在 1–4，双核 NAS 只跑 1 个转码；同一缓存路径的并发转码请求会通过单飞表合并为一次，等待者复用结果。只有转换结果严格小于原图时才写入缓存，失败一律回退原图。AVIF 可以由浏览器直接显示原图，但服务端不做 AVIF 编码，因为低配 ARM 上编码慢且内存开销高。

当前阅读器支持目录和 CBZ/ZIP 两种页来源。归档阅读的页面清单只读 central directory，单页按需解压，不整包解压；解压缓存和转码缓存共用容量与 TTL 清理。若归档来自其他工具，使用 Deflate 或 Stored 压缩的普通 ZIP 均可读取；加密归档会被跳过。

## 主要环境变量

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `ADMIN_USERNAME` | 无 | 首次初始化管理员用户名，必填 |
| `ADMIN_PASSWORD` | 无 | 首次初始化管理员密码，必填 |
| `PORT` | `9063` | 监听端口；Docker Compose 同时用于宿主机映射，未设置 `SERVER_ADDR` 时生效 |
| `SERVER_ADDR` | 空 | 完整监听地址，优先级高于 `PORT`，例如 `0.0.0.0:8080` |
| `DATA_DIR` | `/data` | 数据根目录 |
| `DOWNLOAD_DIR` | `$DATA_DIR/downloads` | 下载目录 |
| `EXPORT_DIR` | `$DATA_DIR/exports` | 导出目录 |
| `TEMP_DIR` | `$DATA_DIR/tmp` | 临时目录 |
| `LOG_DIR` | `$DATA_DIR/logs` | 日志目录 |
| `DB_PATH` | `$DATA_DIR/db/jmcomic.db` | SQLite 文件 |
| `STATIC_DIR` | `/app/web` | 前端静态文件 |
| `JM_SECRET_KEY` | 无 | Base64 编码的 32 字节密钥；不设置则自动生成 `jm.key` |
| `COOKIE_SECURE` | `false` | 通过 HTTPS 反向代理访问时设为 `true` |
| `TRUST_PROXY` | `false` | 仅当应用位于可信反向代理之后时设为 `true`，才会信任 `X-Real-IP` / `X-Forwarded-For` 作为登录限流来源；直连暴露时保持 `false` |
| `LOW_RESOURCE_MODE` | `false` | 设为 `true` 时启用低配 NAS/ARM 预设：降低章节/图片/PDF 导出并发、关闭阅读转码、限制图片缓存与更新检查频率；用户已设置得更保守时不会反向放大 |

## 反向代理与 HTTPS

应用本身只监听 HTTP，适合内网直接访问。需要公网访问时，请在外层使用 Nginx/Caddy 等提供 HTTPS 反向代理，并设置 `COOKIE_SECURE=true`、`TRUST_PROXY=true`。应用响应已带 `X-Content-Type-Options`、`X-Frame-Options`、`Referrer-Policy`、`Permissions-Policy` 和 `Content-Security-Policy`；HSTS 由外层 HTTPS 反向代理添加 `Strict-Transport-Security`。CSP 默认允许同源脚本与内联样式，图片允许同源、`data:`、`blob:` 以及封面兜底域名 `cdn-msp2.jmapiproxy2.cc`、`cdn-msp.18comic.vip`。SSE 需要关闭代理缓冲，例如 Nginx：

```nginx
location / {
    proxy_pass http://127.0.0.1:9063;
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_buffering off;
    proxy_read_timeout 3600s;
}
```

## 任务与清理规则

- 运行中/排队中的下载任务在服务重启后自动续跑；暂停任务保持暂停；失败任务不自动重试，失败原因摘要随任务快照持久化，前端可点击“重试”重新排队。
- 服务启动后会异步尝试用已保存的 JM 账号密码登录；失败只记录日志，不影响 Web 服务，用户仍可在设置页手动登录。
- 上次进程退出时仍在运行的导出任务会标记为 `Interrupted`，由用户重新发起。
- 下载使用 `.下载中-*` 临时目录，在线阅读使用 `.在线阅读中-*` 暂存目录，整章齐全后原子替换正式章节目录；启动时会先恢复或清理中断留下的 `.章节名.replacing-*` 备份（跳过下载/在线阅读临时目录），再清理 `.part`、原子写入临时文件、0 字节图片和超过保留时间的孤儿临时目录。
- 一键下载收藏夹和更新库存都在后台执行，HTTP 请求立即返回，避免反向代理超时；同类任务重复触发会提示已在运行。
- 服务启动时先执行一次维护，之后默认每 24 小时执行一次：清理过期会话、孤儿临时目录、临时 ZIP、过期导出文件、日志、7 天前已结束的下载任务快照，以及 30 天前的审计和导出记录。
- 导出文件默认不自动清理（`exportRetentionDays=0`），可在设置页调整。
- 日志在线查看默认加载最近 5000 行（可在请求中通过 `limit` 调整，服务端上限 20000 行），需要完整日志时使用“下载日志文件”。

设置页「服务端」提供存储占用概览（下载、导出、阅读缓存、临时文件、日志、数据库、密钥）、下载目录所在磁盘的总容量/可用空间/低空间预警（可用低于 10% 或 5 GiB）和「清理过期缓存」按钮，清理规则与每日维护一致；统计结果缓存 60 秒并在后台单飞刷新，清理或删除库存后立即失效。
- 本地库存删除只删除 `downloads/` 下的章节目录或漫画目录，已导出的 PDF/CBZ 保留；有活动下载任务时会阻止删除，删除成功会同步清除阅读进度和缓存。
- 日志默认保留 30 天。

## 备份与升级

也可以在 Web 设置页点击“下载完整备份”，后端会用 `VACUUM INTO` 生成一致性快照（包含 WAL 中尚未落盘的数据），并与 `secrets/jm.key` 一起打包为 ZIP。归档内 `manifest.json` 的 `formatVersion` 为 `2`，逐个记录 `db/jmcomic.db` 与 `secrets/jm.key` 的 `sizeBytes` 和 `sha256`，恢复前会校验大小、摘要与 SQLite 文件头。归档含凭据密钥，请妥善保管。

设置页「服务端」还提供自动备份：默认关闭，启用后可配置间隔（默认 24 小时，范围 1–720 小时）与保留份数（默认 7 份，范围 1–60 份）。服务启动后会立即检查一次，之后每 10 分钟检查是否到期；首次启用自动备份或调整间隔/保留份数时也会即时触发一次，并通过单飞锁避免与定时检查并发重复生成。成功后在 `<DATA_DIR>/backups/auto-backup-<时间>.zip` 生成同格式完整备份并按份数清理旧自动备份，同时写 `auto_backup`/`auto_backup_failed` 审计（失败审计 6 小时内节流）；设置页下方可查看并下载 `backups/` 目录中的自动备份和 `pre-restore-*.zip` 恢复前快照。

恢复推荐先停止 `jmcomic` 服务容器（`docker compose stop`，无需关闭 Docker 服务），再运行 `jmcomic-server restore-backup <备份.zip>`；Docker 部署也停服后执行 `docker compose run --rm jmcomic restore-backup /data/备份.zip`（一次性容器完成校验与原子替换，详见 `docs/deploy.md`）。命令在替换现有数据前会在 `<DATA_DIR>/backups/` 自动生成一份 `pre-restore-<时间>.zip` 快照并最多保留最近 5 份，快照创建失败仅告警、不阻断恢复；不用命令行时，确认容器已停后手动解压覆盖到 `data` 目录再启动即可，但手动覆盖不会自动做校验和恢复前快照，建议先下载或复制一份当前备份。

升级前备份整个 `/data`，至少包含 `db/jmcomic.db` 和 `secrets/jm.key`。SQLite 使用 WAL 模式，在线备份请同时复制 `jmcomic.db`、`jmcomic.db-wal`、`jmcomic.db-shm`，或先停止容器再复制。不要将 SQLite 放在 NFS/SMB 等网络文件系统上。

恢复时把备份目录放回 `/data`，直接启动容器（属主会被自动修正）。

## 本地开发

```bash
pnpm install
pnpm run dev          # 前端，默认 http://localhost:5005
pnpm run lint         # ESLint 检查
pnpm run format:check # Prettier 格式检查
pnpm test             # 前端纯逻辑与组件交互测试（Vitest + @vue/test-utils + happy-dom）
DATA_DIR=./data cargo run -p jmcomic-server
```

后端测试与覆盖率门禁（需先安装 `cargo-llvm-cov` 与 `llvm-tools-preview`）：

```bash
cargo test --workspace
mkdir -p target/coverage && cargo llvm-cov --workspace --lcov --output-path target/coverage/lcov.info --ignore-run-fail
python3 scripts/coverage_gate.py target/coverage/lcov.info --min 99
```

门禁脚本会排除 `test_support.rs` 测试夹具，并剔除带 `// coverage-exclude: 原因` 标注的不可达防御分支后再计算行覆盖率，要求不低于 99%；CI 中同样执行该校验。

直接运行服务端时用 `PORT` 改端口，例如 `PORT=8080 cargo run -p jmcomic-server`；默认监听 `9063`。

浏览器端冒烟与视觉回归测试（Playwright + Pillow，CI 的 `e2e` 任务会自动执行；覆盖桌面/手机视口与分数 DPR、登录、库存搜索与详情/阅读器页码刷新恢复、完整性检查、CBZ 导出历史持久化与导出中心刷新、本地阅读器、未下载章节在线阅读与书架在线续读、在线阅读整章转正式后前端详情/库存/书架自动同步、Webtoon 页间接缝像素检查、设置页存储概览、开启自动备份后即时生成真实备份/备份列表与完整备份下载、库存删除）：

```bash
pnpm run build
cargo build -p jmcomic-server
python3 -m pip install playwright pillow
python3 -m playwright install chromium
python3 scripts/e2e_smoke.py
```

脚本默认启动临时实例并写入一本三页纯白测试漫画，详细参数见 `scripts/AGENTS.md`。

非容器运行时如果不设置 `DATA_DIR`，Linux 默认使用 `/data`，Windows 默认使用 `./data`；本地开发建议显式设置 `DATA_DIR=./data`。静态文件目录默认为 `dist`，先执行 `pnpm run build`，再启动服务端，即可在 `http://localhost:9063` 访问完整页面。

前端通过 Vite 代理或同源部署访问 `/api/v1`；生产环境由 Axum 直接托管 `dist`。

## 密码修改与重置

登录后可在“设置 → 服务端设置”中修改管理员密码；修改成功后其他设备上的登录会立即失效，当前设备保持登录。

已有管理员忘记密码、无法登录时，在容器内执行：

```bash
docker compose exec \
  -e ADMIN_PASSWORD='新密码' \
  jmcomic jmcomic-server reset-admin-password
```

如管理员用户名不是默认值，可额外传入 `ADMIN_USERNAME`。

## 许可

MIT
