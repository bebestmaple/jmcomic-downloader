#!/usr/bin/env python3
"""浏览器端冒烟测试：登录、本地库存、阅读器打开/退出、在线阅读、设置页存储概览与完整备份下载。

默认会启动本仓库编译好的后端二进制（target/debug/jmcomic-server），使用临时数据目录并
自动写入一本带两页图片的测试漫画，然后分别以桌面（1440x900）和手机（390x844）视口访问。
在线阅读流程由浏览器路由拦截模拟 JM 上游漫画详情和在线图片，进度仍写入真实后端数据库。
也可以传入 --base-url 指向已运行的实例（此模式需要目标实例已有登录账号）。

依赖：Python 3.9+、playwright 与 Pillow（`pip install playwright pillow && playwright install chromium`）、
已构建的前端 `pnpm build` 与后端 `cargo build -p jmcomic-server`。
Webtoon 页间接缝回归会以分数 DPR 渲染纯白页面并检查接缝区域像素，确认不会透出黑色背景细线。
"""

from __future__ import annotations

import argparse
import base64
import io
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path
from zipfile import ZipFile

from PIL import Image
from playwright.sync_api import sync_playwright, Page, TimeoutError as PlaywrightTimeoutError

REPO_ROOT = Path(__file__).resolve().parent.parent
TINY_PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Y9Z4p8AAAAASUVORK5CYII="
)


def seed_downloaded_comic(download_dir: Path) -> None:
    """写入一本两页的本地漫画，供库存页和阅读器冒烟使用。"""
    comic_dir = download_dir / "浏览器测试漫画"
    chapter_dir = comic_dir / "第1话"
    chapter_dir.mkdir(parents=True, exist_ok=True)
    metadata = {
        "id": 990001,
        "name": "浏览器测试漫画",
        "addtime": "2024-01-01",
        "description": "冒烟测试用漫画",
        "total_views": "1",
        "likes": "2",
        "chapterInfos": [{"chapterId": 101, "chapterTitle": "第1话", "order": 1}],
        "series_id": "0",
        "comment_total": "0",
        "author": ["测试作者"],
        "tags": ["测试"],
        "works": [],
        "actors": [],
        "related_list": [],
        "liked": False,
        "is_favorite": False,
        "is_aids": False,
    }
    (comic_dir / "元数据.json").write_text(json.dumps(metadata, ensure_ascii=False), encoding="utf-8")
    chapter_meta = {"chapterId": 101, "chapterTitle": "第1话", "order": 1}
    (chapter_dir / "章节元数据.json").write_text(json.dumps(chapter_meta, ensure_ascii=False), encoding="utf-8")
    # Webtoon 接缝检测需要连续纯白页面：任何透出的底色都会在接缝处形成明显暗像素。
    Image.new("RGB", (300, 400), (230, 230, 230)).save(comic_dir / "cover.png")
    for index in (1, 2, 3):
        Image.new("RGB", (800, 1200), (255, 255, 255)).save(chapter_dir / f"{index}.png")


def free_port() -> int:
    """申请一个空闲本地端口。"""
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def wait_for_health(base_url: str, timeout: float = 40.0) -> None:
    """轮询 /health，等待后端启动完成。"""
    deadline = time.time() + timeout
    last_error: Exception | None = None
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(f"{base_url}/health", timeout=2) as response:
                if response.status == 200:
                    return
        except Exception as error:  # noqa: BLE001
            last_error = error
        time.sleep(0.3)
    raise RuntimeError(f"后端启动超时: {last_error}")


def start_server(binary: Path, data_dir: Path) -> tuple[subprocess.Popen, str]:
    """使用临时数据目录启动后端，返回进程与访问地址。"""
    if not binary.is_file():
        raise RuntimeError(f"找不到后端二进制 {binary}，请先执行 cargo build -p jmcomic-server")
    download_dir = data_dir / "downloads"
    for sub in ("downloads", "exports", "tmp", "logs", "db", "secrets"):
        (data_dir / sub).mkdir(parents=True, exist_ok=True)
    seed_downloaded_comic(download_dir)
    port = free_port()
    env = os.environ.copy()
    env.update(
        {
            "DATA_DIR": str(data_dir),
            "DOWNLOAD_DIR": str(download_dir),
            "EXPORT_DIR": str(data_dir / "exports"),
            "TEMP_DIR": str(data_dir / "tmp"),
            "LOG_DIR": str(data_dir / "logs"),
            "DB_PATH": str(data_dir / "db" / "jmcomic.db"),
            "SECRETS_DIR": str(data_dir / "secrets"),
            "STATIC_DIR": str(REPO_ROOT / "dist"),
            "PORT": str(port),
            "ADMIN_USERNAME": "admin",
            "ADMIN_PASSWORD": "SmokeTest12345",
            "DATA_CHOWN": "never",
            "UPSTREAM_CACHE_TTL_SEC": "60",
        }
    )
    process = subprocess.Popen(
        [str(binary)],
        cwd=str(REPO_ROOT),
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.STDOUT,
    )
    base_url = f"http://127.0.0.1:{port}"
    try:
        wait_for_health(base_url)
    except Exception:
        process.terminate()
        raise
    return process, base_url


def assert_no_horizontal_overflow(page: Page, label: str) -> None:
    """校验页面没有横向溢出，保证 PC/平板/手机自适应。"""
    overflow = page.evaluate("() => document.documentElement.scrollWidth - window.innerWidth")
    assert overflow <= 2, f"{label} 出现横向溢出: {overflow}px"


def login(page: Page, base_url: str, username: str, password: str) -> None:
    """打开登录页并登录管理员账号。"""
    page.goto(base_url, wait_until="domcontentloaded")
    page.get_by_placeholder("ADMIN_USERNAME").wait_for(timeout=15000)
    page.get_by_placeholder("ADMIN_USERNAME").fill(username)
    page.get_by_placeholder("ADMIN_PASSWORD").fill(password)
    page.get_by_role("button", name="登录", exact=True).click()
    page.get_by_role("button", name="本地库存").first.wait_for(timeout=15000)


def assert_webtoon_seam(page: Page, artifacts_dir: Path) -> None:
    """在分数 DPR 下检查 Webtoon 相邻页面接缝不含深色像素。"""
    page.evaluate(
        """() => {
          const key = 'jmcomic.reader.settings.v1'
          let settings = {}
          try { settings = JSON.parse(localStorage.getItem(key) || '{}') } catch {}
          Object.assign(settings, {
            mode: 'webtoon',
            background: 'black',
            theme: 'dark',
            preloadAhead: 8,
          })
          localStorage.setItem(key, JSON.stringify(settings))
        }"""
    )
    page.get_by_role("button", name=re.compile(r"^(继续)?阅读$")).first.click()
    page.get_by_role("button", name="退出阅读").wait_for(timeout=15000)
    page.locator(".webtoon-page").nth(1).wait_for(timeout=15000)
    page.wait_for_function(
        """() => {
          const images = Array.from(document.querySelectorAll('.webtoon-page img'))
          return images.length >= 2 && images.slice(0, 2).every((img) => img.complete && img.naturalWidth > 0)
        }""",
        timeout=15000,
    )
    page.evaluate(
        """() => {
          const pages = document.querySelectorAll('.webtoon-page')
          const container = pages[0].closest('.overflow-auto')
          const first = pages[0]
          const seam = first.offsetTop + first.offsetHeight
          container.scrollTop = Math.max(0, seam - container.clientHeight / 2)
        }"""
    )
    page.wait_for_timeout(400)
    geometry = page.evaluate(
        """() => {
          const pages = document.querySelectorAll('.webtoon-page')
          const first = pages[0].getBoundingClientRect()
          const second = pages[1].getBoundingClientRect()
          return {
            left: first.left,
            right: first.right,
            firstBottom: first.bottom,
            secondTop: second.top,
            viewportHeight: window.innerHeight,
          }
        }"""
    )
    assert geometry["firstBottom"] + 0.5 >= geometry["secondTop"], f"相邻页未重叠: {geometry}"
    band_top = max(geometry["secondTop"] - 4, 0)
    band_bottom = min(geometry["firstBottom"] + 4, geometry["viewportHeight"] - 1)
    assert band_bottom - band_top >= 6, f"接缝检测区域异常: {geometry}"
    clip = {
        "x": geometry["left"] + 4,
        "y": band_top,
        "width": max(geometry["right"] - geometry["left"] - 8, 1),
        "height": band_bottom - band_top,
    }
    image_bytes = page.screenshot(clip=clip)
    (artifacts_dir / "desktop-webtoon-seam.png").write_bytes(image_bytes)
    image = Image.open(io.BytesIO(image_bytes)).convert("RGB")
    darkest = min(image.getdata(), key=lambda pixel: 0.299 * pixel[0] + 0.587 * pixel[1] + 0.114 * pixel[2])
    luminance = 0.299 * darkest[0] + 0.587 * darkest[1] + 0.114 * darkest[2]
    assert luminance >= 230, (
        f"Webtoon 页间接缝出现暗像素 rgb{darkest}（亮度 {luminance:.1f}），可能存在黑线"
    )
    page.get_by_role("button", name="退出阅读").click()
    page.get_by_role("button", name="退出阅读").wait_for(state="detached", timeout=10000)


def install_online_reader_mocks(page: Page) -> None:
    """拦截搜索/详情/在线图片请求，返回未下载漫画与在线页面；阅读进度仍走真实后端。"""
    mock_comic = {
        "id": 990099,
        "name": "在线冒烟漫画",
        "addtime": "2025-01-01",
        "description": "在线阅读冒烟测试",
        "total_views": "10",
        "likes": "5",
        "chapterInfos": [
            {
                "chapterId": 201,
                "chapterTitle": "第1话",
                "order": 1,
                "isPdfExported": False,
                "isCbzExported": False,
                "isDownloaded": False,
                "chapterDownloadDir": None,
            },
            {
                "chapterId": 202,
                "chapterTitle": "第2话",
                "order": 2,
                "isPdfExported": False,
                "isCbzExported": False,
                "isDownloaded": False,
                "chapterDownloadDir": None,
            },
        ],
        "series_id": "0",
        "comment_total": "0",
        "author": ["在线作者"],
        "tags": ["在线"],
        "works": [],
        "actors": [],
        "related_list": [],
        "liked": False,
        "is_favorite": False,
        "is_aids": False,
        "isDownloaded": False,
        "comicDownloadDir": None,
    }

    def fulfill_json(route, payload) -> None:
        route.fulfill(status=200, content_type="application/json", body=json.dumps(payload, ensure_ascii=False))

    page.route("**/api/v1/jm/search**", lambda route: fulfill_json(route, {"Comic": mock_comic}))
    page.route("**/api/v1/jm/comics/990099", lambda route: fulfill_json(route, mock_comic))

    def handle_online_pages(route) -> None:
        path = route.request.url.split("?", 1)[0]
        chapter_id = int(path.split("/chapters/", 1)[1].split("/", 1)[0])
        page_count = 3 if chapter_id == 201 else 2
        fulfill_json(
            route,
            {
                "pages": [
                    {"page": index, "url": f"/mock-online/{chapter_id}/{index}.png?v=on1-e2e"}
                    for index in range(1, page_count + 1)
                ],
                "pageCount": page_count,
                "source": "online",
            },
        )

    page.route(
        lambda url: "/api/v1/online/comics/990099/chapters/" in url and url.split("?", 1)[0].endswith("/pages"),
        handle_online_pages,
    )

    def handle_mock_image(route) -> None:
        route.fulfill(status=200, content_type="image/png", body=TINY_PNG)

    page.route(lambda url: "/mock-online/" in url or "/media/albums/" in url, handle_mock_image)


def smoke_online_reading(
    browser,
    base_url: str,
    username: str,
    password: str,
    label: str,
    mobile: bool = False,
) -> None:
    """搜索未下载漫画 -> 在线读 -> 书架在线续读；同时校验手机/桌面布局无横向溢出。"""
    viewport = {"width": 390, "height": 844} if mobile else {"width": 1440, "height": 900}
    context = browser.new_context(
        viewport=viewport,
        is_mobile=mobile,
        has_touch=mobile,
        device_scale_factor=2.625 if mobile else 1.25,
    )
    page = context.new_page()
    page_errors: list[str] = []
    page.on("pageerror", lambda error: page_errors.append(str(error)))
    install_online_reader_mocks(page)
    login(page, base_url, username, password)

    # 手机端搜索页的提交按钮也叫“搜索”，这里明确点导航里的搜索标签，避免误点表单提交。
    page.locator(
        'aside button[title="搜索"]:visible, nav[aria-label="主导航"] button[aria-label="搜索"]:visible'
    ).first.click()
    search_input = page.get_by_placeholder("搜索标题、作者或 JM 号")
    search_input.fill("在线冒烟漫画")
    search_input.press("Enter")
    page.get_by_text(re.compile(r"共 2 章 · 本地 0 章")).wait_for(timeout=15000)
    assert_no_horizontal_overflow(page, f"{label}未下载漫画详情页")
    assert page.get_by_role("button", name="在线阅读 第1话", exact=True).is_visible(), "未下载章节应显示在线读入口"
    assert page.get_by_role("button", name="阅读 第1话", exact=True).count() == 0, "未下载章节不应显示本地阅读按钮"

    page.get_by_role("button", name="在线阅读 第1话", exact=True).click()
    page.get_by_role("button", name="退出阅读").wait_for(timeout=15000)
    page.locator('[title="正在在线阅读，已读页面会自动保存到下载目录"]').wait_for(timeout=15000)
    page.wait_for_function(
        """() => {
          const image = document.querySelector('img[src*="/mock-online/201/1.png"]')
          return image !== null && image.complete && image.naturalWidth > 0
        }""",
        timeout=15000,
    )
    assert_no_horizontal_overflow(page, f"{label}在线阅读器")

    with page.expect_response(
        lambda response: response.url.endswith("/api/v1/reading/progress") and response.request.method == "PUT",
        timeout=15000,
    ) as progress_info:
        page.get_by_role("button", name="退出阅读").click()
    assert progress_info.value.ok, "在线阅读退出时应成功保存进度"
    page.get_by_role("button", name="退出阅读").wait_for(state="detached", timeout=10000)

    page.get_by_role("button", name="书架").first.click()
    shelf_item = page.locator('button[title="继续阅读 在线冒烟漫画：第1话"]')
    shelf_item.wait_for(timeout=15000)
    assert_no_horizontal_overflow(page, f"{label}书架在线续读")
    shelf_item.click()
    page.get_by_role("button", name="退出阅读").wait_for(timeout=15000)
    page.locator('[title="正在在线阅读，已读页面会自动保存到下载目录"]').wait_for(timeout=15000)
    page.get_by_role("button", name="退出阅读").click()
    page.get_by_role("button", name="退出阅读").wait_for(state="detached", timeout=10000)
    assert not page_errors, f"页面脚本错误: {page_errors}"
    context.close()


def smoke_desktop(browser, base_url: str, username: str, password: str, downloads_dir: Path) -> None:
    """桌面视口（1.25 倍分数 DPR）：登录、库存、阅读器、Webtoon 接缝、设置页存储概览与完整备份下载。"""
    context = browser.new_context(viewport={"width": 1440, "height": 900}, device_scale_factor=1.25)
    page = context.new_page()
    page_errors: list[str] = []
    page.on("pageerror", lambda error: page_errors.append(str(error)))
    login(page, base_url, username, password)
    page.get_by_role("button", name="本地库存").first.click()
    page.get_by_text("浏览器测试漫画").first.wait_for(timeout=15000)
    assert_no_horizontal_overflow(page, "桌面本地库存页")

    page.get_by_role("button", name=re.compile(r"^(继续)?阅读$")).first.click()
    page.get_by_role("button", name="退出阅读").wait_for(timeout=15000)
    page.wait_for_timeout(500)
    page.screenshot(path=str(downloads_dir / "desktop-reader.png"))
    page.keyboard.press("Escape")
    page.get_by_role("button", name="退出阅读").wait_for(state="detached", timeout=10000)

    assert_webtoon_seam(page, downloads_dir)

    page.get_by_role("button", name="设置").first.click()
    page.get_by_text("服务端", exact=True).last.click()
    page.get_by_text("存储占用").wait_for(timeout=10000)
    page.get_by_text("下载漫画").first.wait_for(timeout=10000)
    page.get_by_text("在线阅读暂存").first.wait_for(timeout=10000)
    page.get_by_role("button", name="清理过期缓存").click()
    page.get_by_text("清理完成").first.wait_for(timeout=15000)

    with page.expect_download(timeout=20000) as download_info:
        page.get_by_role("button", name="下载完整备份").click()
    download = download_info.value
    backup_path = downloads_dir / "backup.zip"
    download.save_as(str(backup_path))
    with ZipFile(backup_path) as archive:
        names = set(archive.namelist())
        manifest = json.loads(archive.read("manifest.json").decode("utf-8"))
    assert {"manifest.json", "db/jmcomic.db", "secrets/jm.key"}.issubset(names), names
    assert manifest["formatVersion"] == 2, manifest
    manifest_files = {item["path"]: item for item in manifest["files"]}
    assert {"db/jmcomic.db", "secrets/jm.key"}.issubset(manifest_files), manifest
    for entry in manifest_files.values():
        assert entry["sizeBytes"] > 0, entry
        assert re.fullmatch(r"[0-9a-f]{64}", entry["sha256"]), entry
    assert not page_errors, f"页面脚本错误: {page_errors}"
    context.close()


def smoke_mobile(browser, base_url: str, username: str, password: str) -> None:
    """手机视口：底部导航、库存页与阅读器打开/退出、无横向溢出。"""
    context = browser.new_context(
        viewport={"width": 390, "height": 844},
        is_mobile=True,
        has_touch=True,
        device_scale_factor=2.625,
    )
    page = context.new_page()
    page_errors: list[str] = []
    page.on("pageerror", lambda error: page_errors.append(str(error)))
    login(page, base_url, username, password)
    page.get_by_role("button", name="本地库存").first.click()
    page.get_by_text("浏览器测试漫画").first.wait_for(timeout=15000)
    assert_no_horizontal_overflow(page, "手机本地库存页")

    page.get_by_role("button", name=re.compile(r"^(继续)?阅读$")).first.click()
    page.get_by_role("button", name="退出阅读").wait_for(timeout=15000)
    page.wait_for_timeout(500)
    assert_no_horizontal_overflow(page, "手机阅读器")
    page.get_by_role("button", name="退出阅读").click()
    page.get_by_role("button", name="退出阅读").wait_for(state="detached", timeout=10000)
    assert not page_errors, f"页面脚本错误: {page_errors}"
    context.close()


def smoke_delete_comic(browser, base_url: str, username: str, password: str, download_dir: Path) -> None:
    """桌面视口：通过库存卡片删除整本漫画并确认磁盘目录被清理。"""
    context = browser.new_context(viewport={"width": 1280, "height": 900})
    page = context.new_page()
    page_errors: list[str] = []
    page.on("pageerror", lambda error: page_errors.append(str(error)))
    login(page, base_url, username, password)
    page.get_by_role("button", name="本地库存").first.click()
    page.get_by_text("浏览器测试漫画").first.wait_for(timeout=15000)
    page.get_by_role("button", name="删除本地漫画").first.click()
    page.get_by_role("button", name="删除", exact=True).click()
    page.get_by_text("本地还没有已下载的漫画").wait_for(timeout=15000)
    assert not (download_dir / "浏览器测试漫画").exists(), "删除后下载目录仍然存在"
    assert not page_errors, f"页面脚本错误: {page_errors}"
    context.close()


def main() -> int:
    parser = argparse.ArgumentParser(description="JMComic 浏览器冒烟测试")
    parser.add_argument("--base-url", help="已启动实例的访问地址；省略则自动启动本地后端")
    parser.add_argument("--binary", default=str(REPO_ROOT / "target" / "debug" / "jmcomic-server"))
    parser.add_argument("--username", default=os.environ.get("ADMIN_USERNAME", "admin"))
    parser.add_argument("--password", default=os.environ.get("ADMIN_PASSWORD", "SmokeTest12345"))
    parser.add_argument("--chromium", default=os.environ.get("CHROMIUM_PATH", ""))
    parser.add_argument("--keep-data", action="store_true", help="保留临时数据目录与截图")
    args = parser.parse_args()

    temp_dir = Path(tempfile.mkdtemp(prefix="jmcomic-e2e-"))
    artifacts_dir = temp_dir / "artifacts"
    artifacts_dir.mkdir(parents=True, exist_ok=True)
    process: subprocess.Popen | None = None
    try:
        if args.base_url:
            base_url = args.base_url.rstrip("/")
            wait_for_health(base_url)
        else:
            process, base_url = start_server(Path(args.binary), temp_dir / "data")
        browser_path = args.chromium
        if browser_path == "":
            for candidate in (shutil.which("chromium") or "", shutil.which("chromium-browser") or "", "/usr/local/bin/chromium"):
                if candidate and Path(candidate).is_file():
                    browser_path = candidate
                    break
        with sync_playwright() as playwright:
            launch_kwargs = {"headless": True, "args": ["--no-sandbox"]}
            if browser_path:
                launch_kwargs["executable_path"] = browser_path
            browser = playwright.chromium.launch(**launch_kwargs)
            try:
                smoke_desktop(browser, base_url, args.username, args.password, artifacts_dir)
                smoke_mobile(browser, base_url, args.username, args.password)
                smoke_online_reading(browser, base_url, args.username, args.password, "桌面端")
                smoke_online_reading(
                    browser, base_url, args.username, args.password, "手机端", mobile=True
                )
                if args.base_url:
                    print("使用外部实例模式，跳过删除库存测试")
                else:
                    smoke_delete_comic(
                        browser,
                        base_url,
                        args.username,
                        args.password,
                        temp_dir / "data" / "downloads",
                    )
            finally:
                browser.close()
        print(f"浏览器冒烟测试通过：桌面、手机、Webtoon 接缝、在线阅读与库存删除（{base_url}）")
        return 0
    except PlaywrightTimeoutError as error:
        print(f"浏览器冒烟测试超时: {error}", file=sys.stderr)
        return 1
    finally:
        if process is not None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
        if not args.keep_data:
            shutil.rmtree(temp_dir, ignore_errors=True)
        else:
            print(f"测试数据与截图保留在 {temp_dir}")


if __name__ == "__main__":
    sys.exit(main())
