#!/usr/bin/env python3
"""浏览器端冒烟测试：登录、本地库存、阅读器打开/退出、设置页存储概览与完整备份下载。

默认会启动本仓库编译好的后端二进制（target/debug/jmcomic-server），使用临时数据目录并
自动写入一本带两页图片的测试漫画，然后分别以桌面（1440x900）和手机（390x844）视口访问。
也可以传入 --base-url 指向已运行的实例（此模式需要目标实例已有登录账号）。

依赖：Python 3.9+、playwright（`pip install playwright && playwright install chromium`）、
已构建的前端 `pnpm build` 与后端 `cargo build -p jmcomic-server`。
"""

from __future__ import annotations

import argparse
import base64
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
    (comic_dir / "cover.png").write_bytes(TINY_PNG)
    (chapter_dir / "1.png").write_bytes(TINY_PNG)
    (chapter_dir / "2.png").write_bytes(TINY_PNG)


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


def smoke_desktop(browser, base_url: str, username: str, password: str, downloads_dir: Path) -> None:
    """桌面视口：登录、库存、阅读器、设置页存储概览与完整备份下载。"""
    context = browser.new_context(viewport={"width": 1440, "height": 900})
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

    page.get_by_role("button", name="设置").first.click()
    page.get_by_text("服务端", exact=True).last.click()
    page.get_by_text("存储占用").wait_for(timeout=10000)
    page.get_by_text("下载漫画").first.wait_for(timeout=10000)
    page.get_by_role("button", name="清理过期缓存").click()
    page.get_by_text("清理完成").first.wait_for(timeout=15000)

    with page.expect_download(timeout=20000) as download_info:
        page.get_by_role("button", name="下载完整备份").click()
    download = download_info.value
    backup_path = downloads_dir / "backup.zip"
    download.save_as(str(backup_path))
    with ZipFile(backup_path) as archive:
        names = set(archive.namelist())
    assert {"manifest.json", "db/jmcomic.db", "secrets/jm.key"}.issubset(names), names
    assert not page_errors, f"页面脚本错误: {page_errors}"
    context.close()


def smoke_mobile(browser, base_url: str, username: str, password: str) -> None:
    """手机视口：底部导航、库存页与阅读器打开/退出、无横向溢出。"""
    context = browser.new_context(viewport={"width": 390, "height": 844}, is_mobile=True, has_touch=True)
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
            finally:
                browser.close()
        print(f"浏览器冒烟测试通过：桌面与手机视口（{base_url}）")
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
