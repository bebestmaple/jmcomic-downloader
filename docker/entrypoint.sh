#!/bin/sh
# 容器入口：先按 PUID/PGID 修正数据目录属主，再降权启动服务。
# 这样宿主机上已有的下载目录、从别处导入的文件都不需要手动 chown。
set -eu

DATA_DIR="${DATA_DIR:-/data}"
PUID="${PUID:-1000}"
PGID="${PGID:-1000}"
DATA_CHOWN="${DATA_CHOWN:-auto}"

log() {
    printf '[entrypoint] %s\n' "$*"
}

is_number() {
    case "$1" in
        '' | *[!0-9]*) return 1 ;;
        *) return 0 ;;
    esac
}

if ! is_number "$PUID" || ! is_number "$PGID"; then
    log "PUID/PGID 必须是数字，当前为 PUID=$PUID PGID=$PGID"
    exit 1
fi

# compose 里用 user: 指定了非 root 用户时没有改属主的权限，直接以当前用户启动。
if [ "$(id -u)" != "0" ]; then
    if [ "$PUID" != "$(id -u)" ] || [ "$PGID" != "$(id -g)" ]; then
        log "当前以 UID $(id -u):$(id -g) 运行，无法修改属主；PUID/PGID 仅在 root 启动时生效"
    fi
    exec jmcomic-server "$@"
fi

fix_owner() {
    log "修正 $DATA_DIR 属主为 $PUID:$PGID（目录很大时会比较慢，可用 DATA_CHOWN=never 跳过）"
    started=$(date +%s)
    # 只改属主不匹配的条目，比 chown -R 少一遍写入；-xdev 避免跨挂载点。
    if find "$DATA_DIR" -xdev \( ! -uid "$PUID" -o ! -gid "$PGID" \) -exec chown -h "$PUID:$PGID" {} + 2>/dev/null; then
        finished=$(date +%s)
        log "属主修正完成，耗时 $((finished - started)) 秒"
    else
        # 只读挂载、SMB/NFS 不支持 chown 时会走到这里，服务本身仍可启动。
        log "部分条目属主修正失败（只读挂载或文件系统不支持），如遇写入报错请检查挂载参数"
    fi
}

# 自定义 DATA_DIR 时目录可能还不存在，先建出来，后面才好判断属主。
mkdir -p "$DATA_DIR" 2>/dev/null || true

case "$DATA_CHOWN" in
    never | no | off | false | 0)
        log "DATA_CHOWN=$DATA_CHOWN，跳过属主修正"
        ;;
    always | yes | on | true | 1 | force)
        fix_owner
        ;;
    *)
        # auto：只看数据根目录、它的直接子目录，以及各子目录下的一层条目。
        # 目的是抓住"往 downloads 里拷了一部漫画"这类最常见的属主不一致，同时
        # 避免每次启动都遍历整库（几十万文件在 ARM NAS 上要几十秒）。
        need_fix=0
        for path in "$DATA_DIR" "$DATA_DIR/downloads" "$DATA_DIR/exports" "$DATA_DIR/tmp" "$DATA_DIR/logs" "$DATA_DIR/db" "$DATA_DIR/secrets" "$DATA_DIR/cache"; do
            [ -e "$path" ] || continue
            if find "$path" -maxdepth 1 \( ! -uid "$PUID" -o ! -gid "$PGID" \) -print -quit 2>/dev/null | grep -q .; then
                need_fix=1
                break
            fi
        done
        if [ "$need_fix" = "1" ]; then
            fix_owner
        fi
        ;;
esac

if [ "$PUID" = "0" ]; then
    exec jmcomic-server "$@"
fi

if ! command -v setpriv >/dev/null 2>&1; then
    log "镜像内缺少 setpriv，无法降权到 PUID/PGID，请提交 issue"
    exit 1
fi

exec setpriv --reuid="$PUID" --regid="$PGID" --clear-groups jmcomic-server "$@"