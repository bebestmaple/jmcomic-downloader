#!/usr/bin/env python3
"""后端行覆盖率门禁脚本。

读取 `cargo llvm-cov --workspace --lcov` 导出的 lcov 文件，按项目约定过滤后再计算覆盖率：

1. 统计口径排除测试夹具文件（默认匹配 `test_support.rs`），这类文件只服务于测试，
   不应计入业务代码覆盖率；
2. 支持源码里的排除标注，用于确实不可达的防御分支（锁中毒、并发竞态、平台专属分支、
   日志宏展开行、测试专用辅助分支等）：
   - 行尾标注：`// coverage-exclude` 或 `// coverage-exclude: 原因`
   - 区域标注：`// coverage-exclude-start` 与 `// coverage-exclude-end` 之间全部排除
3. 行覆盖率低于阈值（默认 99%）时返回非零退出码，供 CI 门禁使用。

用法：
    python3 scripts/coverage_gate.py target/coverage/lcov.info --min 99
"""

from __future__ import annotations

import argparse
import re
import sys
from collections import defaultdict
from pathlib import Path

# 默认排除的测试夹具文件（按文件名结尾匹配）
DEFAULT_IGNORE_PATTERN = r"(?:^|/)test_support\.rs$"

LINE_EXCLUDE_RE = re.compile(r"//\s*coverage-exclude(?:\s*[:：]\s*.*)?\s*$")
BLOCK_START_RE = re.compile(r"//\s*coverage-exclude-start\b")
BLOCK_END_RE = re.compile(r"//\s*coverage-exclude-end\b")
# 行尾标注只识别注释形式；`coverage-exclude-start` 不能误命中行标注
LINE_EXCLUDE_ONLY_RE = re.compile(r"//\s*coverage-exclude(?!-start|-end)(?:\s*[:：].*)?\s*$")


def parse_lcov(path: Path) -> dict[str, dict[int, int]]:
    """解析 lcov，返回 {源文件路径: {行号: 命中次数}}。"""
    records: dict[str, dict[int, int]] = defaultdict(dict)
    current: str | None = None
    with path.open("r", encoding="utf-8", errors="replace") as handle:
        for raw in handle:
            line = raw.strip()
            if line.startswith("SF:"):
                current = line[3:]
                records.setdefault(current, {})
            elif line.startswith("DA:") and current is not None:
                parts = line[3:].split(",")
                if len(parts) >= 2:
                    lineno = int(parts[0])
                    hits = int(parts[1])
                    # 同一行出现多条 DA 时取最大值
                    records[current][lineno] = max(records[current].get(lineno, 0), hits)
            elif line == "end_of_record":
                current = None
    return records


def annotation_excluded_lines(source: Path) -> set[int]:
    """读取源码中的覆盖率排除标注，返回需要排除的行号集合。"""
    try:
        lines = source.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return set()
    excluded: set[int] = set()
    in_block = False
    for index, text in enumerate(lines, start=1):
        if BLOCK_START_RE.search(text):
            in_block = True
            excluded.add(index)
            continue
        if BLOCK_END_RE.search(text):
            if in_block:
                excluded.add(index)
            in_block = False
            continue
        if in_block:
            excluded.add(index)
            continue
        if LINE_EXCLUDE_ONLY_RE.search(text):
            excluded.add(index)
    if in_block:
        print(f"警告：{source} 存在未闭合的 coverage-exclude-start 标注", file=sys.stderr)
    return excluded


def render_filtered_lcov(
    records: dict[str, dict[int, int]],
    ignored: list[str],
    excluded: dict[str, set[int]],
) -> str:
    """按过滤结果生成精简 lcov 文本，便于上传或本地查看。"""
    chunks: list[str] = []
    for source, lines in sorted(records.items()):
        if source in ignored:
            continue
        skip = excluded.get(source, set())
        kept = [(no, hits) for no, hits in sorted(lines.items()) if no not in skip]
        if not kept:
            continue
        chunks.append(f"SF:{source}")
        for no, hits in kept:
            chunks.append(f"DA:{no},{hits}")
        chunks.append("end_of_record")
    return "\n".join(chunks) + ("\n" if chunks else "")


def main() -> int:
    parser = argparse.ArgumentParser(description="后端行覆盖率门禁（排除测试夹具与标注行）")
    parser.add_argument("lcov", type=Path, help="cargo llvm-cov 导出的 lcov.info")
    parser.add_argument("--min", type=float, default=99.0, help="最低行覆盖率百分比，默认 99")
    parser.add_argument(
        "--ignore-filename-regex",
        action="append",
        default=[],
        help="额外排除的文件路径正则，可重复传入",
    )
    parser.add_argument("--output", type=Path, help="写出过滤后的 lcov 文件")
    parser.add_argument(
        "--list-uncovered",
        type=int,
        default=0,
        metavar="N",
        help="打印未覆盖行数最多的前 N 个文件及其未覆盖行",
    )
    args = parser.parse_args()

    if not args.lcov.is_file():
        print(f"找不到覆盖率文件：{args.lcov}", file=sys.stderr)
        return 2

    patterns = [re.compile(DEFAULT_IGNORE_PATTERN)] + [
        re.compile(pattern) for pattern in args.ignore_filename_regex
    ]
    raw_records = parse_lcov(args.lcov)

    ignored: set[str] = set()
    filtered: dict[str, dict[int, int]] = {}
    excluded_cache: dict[str, set[int]] = {}
    for source, lines in raw_records.items():
        # 统一用相对项目根的路径判断，兼容绝对路径与相对路径
        normalized = source.replace("\\", "/")
        if any(pattern.search(normalized) for pattern in patterns):
            ignored.add(source)
            continue
        keep: dict[int, int] = {}
        excluded = annotation_excluded_lines(Path(source))
        excluded_cache[source] = excluded
        for no, hits in lines.items():
            if no in excluded:
                continue
            keep[no] = hits
        if keep:
            filtered[source] = keep

    total = sum(len(lines) for lines in filtered.values())
    covered = sum(1 for lines in filtered.values() for hits in lines.values() if hits > 0)
    missed = total - covered
    percent = (covered / total * 100.0) if total else 100.0

    print("覆盖率统计（已排除测试夹具与标注行）：")
    print(f"  统计行数：{total}")
    print(f"  覆盖行数：{covered}")
    print(f"  未覆盖行：{missed}")
    print(f"  行覆盖率：{percent:.2f}%（门禁阈值 {args.min:.2f}%）")
    if ignored:
        print(f"  已排除夹具文件：{len(ignored)} 个")

    if args.output:
        args.output.write_text(
            render_filtered_lcov(raw_records, ignored, excluded_cache), encoding="utf-8"
        )
        print(f"  过滤后的 lcov：{args.output}")

    if args.list_uncovered > 0:
        ranked = sorted(
            (
                (sum(1 for hits in lines.values() if hits == 0), source, lines)
                for source, lines in filtered.items()
            ),
            key=lambda item: item[0],
            reverse=True,
        )
        print(f"\n未覆盖行最多的 {args.list_uncovered} 个文件：")
        for count, source, lines in ranked[: args.list_uncovered]:
            if count == 0:
                break
            missing = [no for no, hits in sorted(lines.items()) if hits == 0]
            print(f"  {count:>4}  {source}: {missing[:40]}")

    if percent + 1e-9 < args.min:
        print(
            f"\n覆盖率门禁未通过：{percent:.2f}% < {args.min:.2f}%",
            file=sys.stderr,
        )
        return 1
    print("\n覆盖率门禁通过")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
