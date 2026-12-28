# 部署手册

面向 NAS 或个人服务器的自托管部署。单管理员、HTTP、SQLite，不需要额外的数据库、Redis 或消息队列，一个容器 + 一个数据目录即可运行。

如果你只想先跑起来看效果，直接跳到「3. 准备 compose 与 .env」；第一次部署建议从头读一遍，尤其是目录权限和备份两节。

## 1. 部署前确认

| 项目 | 要求 | 检查命令 |
| --- | --- | --- |
| 架构 | `linux/amd64` 或 `linux/arm64` | `uname -m`（`x86_64` / `aarch64`） |
| Docker | Engine 20.10+，建议 24+ | `docker version` |
| Compose | v2 插件（`docker compose`） | `docker compose version` |
| 端口 | 默认 `9063`，可改 | `ss -lntp \| grep 9063` |
| 磁盘 | 下载目录 + 导出目录 + 缓存 | `df -h` |

低配设备（1 核 512MB）可以跑，但阅读时开启图片转码会明显吃 CPU，建议保持默认关闭；也可以在 `.env` 增加 `LOW_RESOURCE_MODE=true` 一键套用保守的并发、缓存、转码与更新检查预设。

## 2. 获取镜像

镜像发布在 GitHub Container Registry：

```bash
docker pull ghcr.io/bebestmaple/jmcomic-downloader:reader
```

标签含义：

| 标签 | 来源 | 用途 |
| --- | --- | --- |
| `latest` | 推送 `v*` 标签时的最新正式版 | 想跟稳定版就用它 |
| `1.2.3`、`1.2` | 推送 `v*` 标签 | 固定版本，升级可控 |
| `reader` | `reader` 分支最新提交 | 功能分支试用 |
| `sha-a1b2c3d` | 单个提交 | 精确回滚到某次构建 |

镜像默认只构建 `linux/amd64`。需要 `arm64` 时在 GitHub Actions 手动触发 `Publish Docker Image`，把 `platforms` 填为 `linux/amd64,linux/arm64`，或用本地构建；`docker pull` 会选择本地已发布架构的镜像。想确认拉到的架构：

```bash
docker image inspect ghcr.io/bebestmaple/jmcomic-downloader:reader \
  --format '{{.Architecture}}/{{.Os}}'
```

**拉取报 `denied` 或 `unauthorized`**：说明 GHCR 上的包还是私有的。两种做法，任选其一：

- 在 GitHub 仓库的 `Packages` 页面把该镜像的可见性改成 `Public`，之后匿名可拉。
- 保持私有，用带 `read:packages` 权限的 PAT 登录后再拉：

```bash
echo '<你的PAT>' | docker login ghcr.io -u <你的GitHub用户名> --password-stdin
```

**大陆网络拉不动 GHCR**：不要随便用第三方公共加速站（镜像内容不可控）。稳妥做法是自己中转一次：

```bash
# 在能访问 GHCR 的机器上
docker pull ghcr.io/bebestmaple/jmcomic-downloader:reader
docker save ghcr.io/bebestmaple/jmcomic-downloader:reader -o jmcomic-reader.tar
# 拷到 NAS 后
docker load -i jmcomic-reader.tar
```

或者把镜像 `docker tag` 到你自己的 Harbor / Nexus / 私有 registry 再推上去，NAS 从内网仓库拉。

## 3. 准备 compose 与 .env

新建一个部署目录，例如 `/srv/jmcomic`，在里面放两个文件。

`compose.yaml`：

```yaml
services:
  jmcomic:
    image: ghcr.io/bebestmaple/jmcomic-downloader:reader
    container_name: jmcomic-downloader
    restart: unless-stopped
    ports:
      # 左边是宿主机端口，想换端口改这里（同时改下面的 PORT）
      - "9063:9063"
    environment:
      ADMIN_USERNAME: ${ADMIN_USERNAME}
      ADMIN_PASSWORD: ${ADMIN_PASSWORD}
      PORT: "9063"
      # 低配 NAS / ARM 设备可设为 true，自动收紧并发与缓存
      LOW_RESOURCE_MODE: "false"
      TZ: Asia/Shanghai
    volumes:
      # 配置、数据库、日志、阅读缓存都在这一个目录里
      - ./data:/data
    # 停止时给正在写入的章节留出收尾时间
    stop_grace_period: 30s
    logging:
      driver: json-file
      options:
        max-size: "10m"
        max-file: "3"
```

`.env`：

```dotenv
ADMIN_USERNAME=admin
ADMIN_PASSWORD=换成一个足够长的密码
```

`ADMIN_PASSWORD` 至少 8 位（服务端强制），建议 12 位以上，不要用站内其他站点的同款密码。

### 目录权限

容器入口会先用 root 修正 `/data` 的属主，再降权到 `PUID:PGID`（默认 `1000:1000`）运行服务，所以**一般不需要手动 chown**：

```bash
sudo mkdir -p /srv/jmcomic/data
# 不需要 chown，首次启动会自动处理
```

三个相关变量：

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `PUID` / `PGID` | `1000` / `1000` | 容器内运行用户。群晖常见 `1026:100`，用 `id -u`、`id -g` 查自己的值填进去即可 |
| `DATA_CHOWN` | `auto` | `auto` 启动时检查 `/data` 及一级子目录属主，不匹配才全量修正；`always` 每次启动都修正；`never` 不处理 |

`auto` 是有意做得比较克制的：几千个章节的数据目录全量遍历不便宜，正常启动不会每次都扫。从别处往 `downloads/` 拷了文件、或者看到写入报权限错误时，执行一次：

```bash
docker compose restart      # 先把 DATA_CHOWN 改成 always，或直接执行下面这条
docker compose exec -u 0 jmcomic chown -R 1000:1000 /data/downloads
```

如果不用 `PUID/PGID`、而是习惯在 compose 里写 `user: "1026:100"`，也能正常工作：此时容器不是 root 启动，入口脚本会跳过属主修正，直接用该用户运行，目录权限需要你自己保证。

## 4. 首次启动

```bash
cd /srv/jmcomic
docker compose config      # 先确认变量都替换成功
docker compose up -d
docker compose logs -f --tail 100
```

正常日志里会出现两行关键信息：

```
已初始化管理员账号  username=admin
JMComic Web 服务已启动  addr=0.0.0.0:9063
```

浏览器打开 `http://<服务器IP>:9063`，用 `.env` 里的账号登录。

首次启动做了这些事，都属于预期行为：

- 在 `data/db/jmcomic.db` 建库、建表；在 `data/secrets/jm.key` 生成配置加密密钥。
- 用 `ADMIN_USERNAME` / `ADMIN_PASSWORD` 创建唯一管理员（Argon2id 哈希）。**数据库里已有管理员后这两个变量会被忽略**，可以从 `.env` 删掉。
- 执行一次启动清理：清理上次中断留下的 `.part` 文件、0 字节图片、超期的孤儿临时目录（包括未读完的 `.在线阅读中-*` 暂存目录）。
- 把上次退出时还在运行的下载任务恢复为继续下载；导出任务标记为中断，需要你重新发起。

健康检查：

```bash
curl -s http://127.0.0.1:9063/health
# {"status":"ok","version":"reader-a1b2c3d","uptimeSeconds":12}
```

`version` 是构建时注入的，能直接对上镜像标签，反馈问题时带上它。

## 5. 数据目录与环境变量

容器内默认布局：

| 路径 | 用途 | 覆盖变量 |
| --- | --- | --- |
| `/data/downloads` | 漫画下载目录 | `DOWNLOAD_DIR` |
| `/data/exports` | CBZ/PDF 导出目录 | `EXPORT_DIR` |
| `/data/tmp` | 临时文件、临时 ZIP | `TEMP_DIR` |
| `/data/logs` | 文件日志（默认只输出到 stdout） | `LOG_DIR` |
| `/data/db/jmcomic.db` | SQLite 数据库 | `DB_PATH` |
| `/data/secrets/jm.key` | 配置加密密钥 | `SECRETS_DIR` |
| `/data/cache/reader-images` | 阅读解压/转码缓存，可随时删 | — |

常用变量：

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `ADMIN_USERNAME` / `ADMIN_PASSWORD` | 无 | 仅首次初始化需要，之后忽略 |
| `PORT` | `9063` | 监听端口 |
| `SERVER_ADDR` | 空 | 完整监听地址，优先级高于 `PORT`，如 `0.0.0.0:8080` |
| `JM_SECRET_KEY` | 无 | Base64 的 32 字节密钥；不设置则自动生成 `jm.key` |
| `COOKIE_SECURE` | `false` | 走 HTTPS 反代时设为 `true` |
| `TRUST_PROXY` | `false` | 只在可信反向代理之后设为 `true`，用于按真实客户端地址统计登录失败；直连部署必须保持 `false` |
| `UPSTREAM_CACHE_TTL_SEC` | `60` | 搜索、推荐、排行、详情、收藏夹、每周必看、用户资料等只读接口的进程内缓存秒数；`0` 禁用。登录、清凭据、同步收藏夹和保存配置会自动清空缓存 |
| `PUID` / `PGID` | `1000` / `1000` | 容器内运行用户，与宿主机目录属主对齐即可 |
| `DATA_CHOWN` | `auto` | 启动时是否修正 `/data` 属主：`auto` / `always` / `never` |
| `LOW_RESOURCE_MODE` | `false` | 设为 `true`/`1`/`yes`/`on` 启用低配 NAS/ARM 预设：章节并发 2、图片并发 4、PDF 导出并发 1、关闭阅读转码、图片缓存上限 256MB、目录扫描缓存至少 60 秒、更新检查单批最多 10 本且间隔至少 10 秒；已手动调得更保守的值不会被放大 |
| `TZ` | 镜像内为 `Asia/Shanghai` | 影响日志时间与定时任务 |

已经把漫画下载在别的盘上时，单独挂一个卷即可：

```yaml
    volumes:
      - ./data:/data
      - /volume1/media/comics:/data/downloads
      - /volume1/media/exports:/data/exports
```

桌面版的下载目录可以直接这样挂进来：服务会扫描 `元数据.json` / `章节元数据.json` 识别已有漫画，不需要迁移数据库。挂载必须是可写，因为下载、导出、清理都要写这个目录。

## 6. 反向代理（可选）

内网直连 HTTP 就够了。需要公网访问时，在外层用 Nginx/Caddy 终止 TLS，并设置 `COOKIE_SECURE=true`、`TRUST_PROXY=true`；直连内网 HTTP 访问则保持 `TRUST_PROXY=false`，避免客户端伪造代理头绕过登录限流。

应用响应自带 `X-Content-Type-Options`、`X-Frame-Options`、`Referrer-Policy`、`Permissions-Policy` 与 `Content-Security-Policy`（脚本仅同源、样式允许内联、图片允许同源/data/blob 及封面兜底域名 `cdn-msp2.jmapiproxy2.cc`、`cdn-msp.18comic.vip`）。应用本身不发送 HSTS；公网 HTTPS 反代建议在 server 块添加 `add_header Strict-Transport-Security "max-age=31536000; includeSubDomains" always;`，纯内网 HTTP 不要加。

```nginx
server {
    listen 443 ssl;
    server_name comic.example.com;
    # ssl_certificate / ssl_certificate_key 自行配置

    client_max_body_size 32m;

    location / {
        proxy_pass http://127.0.0.1:9063;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        # SSE 进度推送必须关闭缓冲，否则页面要等到连接结束才更新
        proxy_buffering off;
        proxy_cache off;
        proxy_read_timeout 3600s;
    }
}
```

下载 PDF/CBZ 是流式响应，反向代理的读超时不要设得太短；`proxy_buffering off` 对阅读图片也更友好。反向代理不要覆盖或删掉应用返回的 `Content-Security-Policy`，否则前端封面兜底图或脚本加载行为可能与浏览器策略不一致。

## 7. 升级与回滚

升级前先备份（见下一节），然后：

```bash
cd /srv/jmcomic
docker compose pull
docker compose up -d
docker compose logs -f --tail 50
```

想精确控制版本，就把 compose 里的 `:reader` 换成 `:sha-a1b2c3d` 或 `:1.2.3`。回滚同理：改回旧标签，`docker compose up -d`。

数据库升级由服务自动完成，升级前会在 `data/db/` 旁生成 `jmcomic-backup-*.db` 快照（保留最近 3 份）。跨大版本降级不保证兼容，回滚镜像时请同时恢复对应备份。当前 schema v4 会为旧库的 `reading_progress` 自动补充 `comic_name`、`chapter_title` 列（用于未下载章节在线阅读进入书架续读），原有阅读进度保留；直接更新运行中的 Docker 镜像即可完成迁移，不需要手工改库。

## 8. 备份与恢复

需要备份的只有数据目录，重点是三样：

- `data/db/jmcomic.db`（配置、用户、会话、任务、阅读进度）
- `data/secrets/jm.key`（JM 账号密码的加密密钥）
- `data/downloads`、`data/exports`（漫画本体）

在线备份数据库有两条路：

1. 登录后在「设置 → 服务端设置」点「下载完整备份」，后端用 `VACUUM INTO` 生成一致性快照（包含尚未落盘的 WAL 数据），再连同 `secrets/jm.key` 打包成 `jmcomic-backup-*.zip`。若密钥来自 `JM_SECRET_KEY` 环境变量，归档里同样会写入 `secrets/jm.key`，方便换机恢复。
2. 停机复制整个 `data`：`docker compose stop && tar czf backup.tgz data && docker compose start`。

同一设置页还支持自动备份（默认关闭）：启用后可设置间隔小时（默认 24，范围 1–720）和保留份数（默认 7，范围 1–60）。服务启动后会立即检查一次，之后每 10 分钟检查是否到期；首次启用或调整间隔/保留份数后会即时触发一次备份，单飞锁会避免与定时检查并发重复生成。到期后在 `data/backups/auto-backup-<时间>.zip` 生成备份并按份数清理旧自动备份；设置页「服务端」下方会列出 `data/backups/` 中已有的自动备份（`auto-backup-*.zip`）和恢复前快照（`pre-restore-*.zip`），可直接点击下载。注意 `data/backups/` 位于数据目录内，纳入整目录复制或异地备份时请按需保留。

备份 ZIP 的目录结构与 `data` 一致：`manifest.json`（`formatVersion=2`，含生成时间及每个文件的 `path`/`sizeBytes`/`sha256`）、`db/jmcomic.db`、`secrets/jm.key`。归档包含凭据加密密钥，请与数据库同等谨慎保管。

如果直接热拷贝文件，WAL 模式下要同时复制 `jmcomic.db`、`jmcomic.db-wal`、`jmcomic.db-shm` 三个文件，否则可能拿到不一致的状态。

恢复推荐使用内置校验命令（服务必须停止，实例锁会拒绝并发运行）。把备份 ZIP 放到数据目录后执行：

```bash
cd /srv/jmcomic
docker compose stop
cp /path/to/jmcomic-backup-xxxx.zip ./data/
docker compose run --rm jmcomic restore-backup /data/jmcomic-backup-xxxx.zip
docker compose start
```

命令会校验 `manifest.json` 中每个文件的大小与 SHA-256、确认数据库文件头合法，支持兼容旧版 `formatVersion=1` 的无校验归档；校验全部通过后先在 `data/backups/` 生成一份 `pre-restore-<时间>.zip` 恢复前快照（最多保留最近 5 份；快照创建失败只记录警告，不阻断恢复），再原子替换数据库与 `secrets/jm.key`，并清理旧的 `-wal`/`-shm`/`-journal` 文件；失败不会改动现有数据。Docker 外的裸部署可直接运行 `jmcomic-server restore-backup <备份.zip>`。

> 这里的“停服”指停止 `jmcomic` 服务容器，不是关闭 Docker 服务：`docker compose stop` 后 Docker 仍在运行，`docker compose run --rm jmcomic restore-backup ...` 会启动一次性容器完成恢复，不需要主服务容器处于运行状态。如果 NAS 界面不方便执行容器命令，也可以在确认 `jmcomic` 容器已停止后，手动把备份 ZIP 中的 `db/`、`secrets/` 解压覆盖回 `data` 目录，再启动服务；手动覆盖不会自动做完整性校验，也不会生成恢复前快照，操作前建议先在设置页下载或复制一份当前备份。

也可以手动恢复：停容器 → 解压备份 ZIP 覆盖 `data`（或把备份目录放回原位）→ 启动（入口脚本会把属主修正成 `PUID:PGID`）。若运行环境设置了 `JM_SECRET_KEY`，恢复后请保持原来的值或取消该变量以使用归档中的 `secrets/jm.key`。**`jm.key` 丢了不会影响登录，但已保存的 JM 账号密码解不开**，需要在设置页重新登录一次 JM。

SQLite 不要放在 NFS/SMB 上，网络文件系统的锁语义会让数据库损坏；下载目录放网络盘只是慢，数据库放网络盘会出事。

## 9. 低配设备调优

在「设置 → 阅读器」里调整，改完立即生效，不需要重启：

- 关闭「阅读时转码」（默认关）。开启后服务端要解码再编码，双核 NAS 会明显卡顿。
- Webtoon 预取页数默认 8；2 核或 2GB 内存以下设备首次打开会自动降到 4，可再手动降到 2–4。预取图片最多同时加载 2 张，窗口移动或切章会取消过期请求。在线阅读不创建下载任务，已读页面会边看边保存到下载目录的隐藏暂存目录（`.在线阅读中-*`），整章页面齐全后自动转为正式已下载章节；未读完整章的暂存目录超过临时文件保留时间会被维护任务清理，重新打开时按需回源。
- 阅读缓存默认保留 24 小时、上限 512MB；磁盘紧张时把上限调到 128–256MB，或设为 `0` 不限制但记得定期清。
- 「设置 → 服务端」的存储占用会显示下载目录所在磁盘可用空间；可用低于 10% 或 5 GiB 时会标红提示。统计结果缓存 60 秒并在后台单飞刷新，清理缓存或删除漫画后会立即刷新。
- 空间不足时可以在「本地库存」卡片上删除不需要的章节或整本漫画（支持勾选批量删除）；删除只清理 `downloads/` 原图，已导出的 PDF/CBZ 不受影响，进行中的下载任务需先取消或等待结束。
- 导出 PDF/CBZ 是 CPU + 磁盘密集操作，低配设备上一次只导出一本。
- 不想逐项调整时设置环境变量 `LOW_RESOURCE_MODE=true`（见第 5 节），重启后自动应用低配预设；已设置得更保守的配置不会被放大。

日常维护默认每 24 小时跑一次，启动时也会跑一次；它会清理超期导出、临时 ZIP、日志和阅读缓存，不需要额外配置 cron。

## 10. 忘记密码

```bash
docker compose exec -e ADMIN_PASSWORD='新密码' jmcomic \
  jmcomic-server reset-admin-password
```

用户名不是 `admin` 时再传一个 `-e ADMIN_USERNAME=你的用户名`。重置后所有已登录会话立即失效。

## 11. 常见问题

| 现象 | 原因 | 处理 |
| --- | --- | --- |
| 容器启动即退出，日志提示 `首次启动必须提供 ADMIN_PASSWORD` | 数据库里没有管理员，又没给环境变量 | 在 `.env` 补 `ADMIN_USERNAME` / `ADMIN_PASSWORD` |
| `Permission denied` / `Read-only file system` | 数据目录属主与 `PUID/PGID` 不一致，或挂载为只读 | 设 `DATA_CHOWN=always` 重启；仍失败则 `docker compose exec -u 0 jmcomic chown -R 1000:1000 /data` |
| 导入的漫画读不出来 / 封面空白 | 外部文件属主不是 `PUID` | 同上，重启一次即可自动修正 |
| 空章节目录曾显示已下载、无法阅读也无法重下 | 旧版本只凭 `章节元数据.json` 就判为已下载 | 升级镜像后重新打开库存/详情即可识别空目录并恢复勾选；有真实图片的新目录在缓存过期后（默认 1 分钟内）恢复可读，旧版空目录不会补建元数据，已导出的 CBZ 仍可阅读；也可在漫画详情点“检查完整性”定位空目录/损坏图片/缺页章节并直接重新下载 |
| 页面 404 或白屏 | 镜像里没有前端产物 | 用官方镜像；自己构建时确认 `pnpm build` 成功 |
| 登录成功后立刻掉线 | `COOKIE_SECURE=true` 但走的是 HTTP | 改回 `false`，或补上 HTTPS |
| 反向代理后所有登录共用一个限流计数 | `TRUST_PROXY=false`，服务端只看到代理地址 | 确认代理会覆盖 `X-Real-IP` 后设置 `TRUST_PROXY=true` |
| `docker pull` 报 `no matching manifest` | 架构不匹配（默认只发布 `linux/amd64`） | 在 Actions 手动触发 Publish 并填写 `platforms=linux/amd64,linux/arm64`，或本地构建；32 位 ARM 需自行构建 |
| 端口被占用 | 宿主机已有服务 | 改 `.env` 的 `PORT` 和 compose 的端口映射，两处保持一致 |
| 日志时间差 8 小时 | 容器时区 | 设置 `TZ=Asia/Shanghai` |
| 下载一直失败 | 站点不可达或被限流 | 检查容器出口网络；在设置页确认 JM 登录状态 |
| 阅读很卡、CPU 打满 | 开启了图片转码 | 关闭转码，或降低预取页数 |
| 磁盘持续增长 | 导出文件/阅读缓存/漫画库存堆积 | 设置页开启导出自动清理（`0` 表示不清理），手动清理过期缓存，或在本地库存删除不需要的章节/整本漫画 |
| 设置页提示磁盘空间不足 | 下载目录所在磁盘可用低于 10% 或 5 GiB | 清理过期缓存、删除不需要的已下载漫画，或扩容/迁移下载目录 |
| 删除漫画提示仍有下载任务 | 章节处于排队、下载中或暂停状态 | 先在进度页取消任务或等待结束，再删除库存 |
| 前端封面兜底图不显示 | CSP 拦住了新的外链图片域名 | 确认只使用已放行的封面域名，或更新 `router.rs` 的 CSP 常量并重启 |

看日志：`docker compose logs -f --tail 200`。需要长期留存时在设置页打开文件日志，并设置保留天数（默认 30 天）。

## 12. 部署验收清单

跑完下面这些，基本可以确认部署可用：

- [ ] `curl /health` 返回 `status: ok`，`version` 与镜像标签对得上
- [ ] 用管理员账号登录成功，刷新页面仍保持登录
- [ ] 搜索能返回结果，收藏夹能打开
- [ ] 下载 1 话，进度条实时更新（SSE 正常），文件落到 `data/downloads`
- [ ] 暂停再继续、失败重试可用
- [ ] 导出 CBZ，能从浏览器下载；导出目录出现文件
- [ ] 阅读器能打开刚下载的章节，翻页、Webtoon、手机手势正常
- [ ] 未下载章节在章节列表点“在线读”能直接打开阅读，`data/downloads` 不新增目录、下载任务列表不新增任务；书架“继续阅读”可打开在线章节
- [ ] 关闭浏览器重进，「继续阅读」回到上次页码
- [ ] 重启容器，未完成的下载任务自动续跑
- [ ] 设置页「服务端」能看到存储占用明细、磁盘可用空间与低空间状态，「清理过期缓存」可执行
- [ ] 本地库存可删除单章/整本漫画，删除后磁盘文件、阅读进度和书架记录同步消失，已导出文件不受影响
- [ ] 手机与桌面 Webtoon 模式相邻页面之间没有明显黑线，页面无横向滚动
- [ ] 设置页能下载完整备份，ZIP 可解压并包含 `manifest.json`（`formatVersion=2`，含 `sizeBytes`/`sha256`）、`db/jmcomic.db`、`secrets/jm.key`
- [ ] 停服后 `docker compose run --rm jmcomic restore-backup /data/<备份.zip>` 能校验并恢复成功