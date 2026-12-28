"""Read the Layer-1 operator overview, search by keyword, or inspect one category/operator."""
import sys

# Keep this operator.py out of argparse's standard-library imports.
if __name__ == "__main__" and not getattr(sys.flags, 'safe_path', False):
    del sys.path[0]

import argparse
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "references"


def search_operators(files, keyword, category=None):
    needle = keyword.strip().lower()
    if not needle:
        raise ValueError("--search 关键词不能为空")
    targets = {category: files[category]} if category else files
    matches = []
    for cat, path in targets.items():
        text = path.read_text(encoding="utf-8")
        _, *sections = text.split("\n## ")
        for block in sections:
            lines = block.strip().splitlines()
            name = lines[0].strip()
            if needle in cat.lower() or needle in name.lower() or needle in block.lower():
                sig = next(
                    (ln.strip() for ln in lines[1:] if ln.strip().startswith("pub ")),
                    "",
                )
                matches.append((cat, name, sig))
    if not matches:
        print(f"未找到匹配 '{keyword.strip()}' 的算子")
        return
    for cat, name, sig in matches:
        line = f"{cat}.{name}"
        if sig:
            line += f" — {sig}"
        print(line)
        print(f"  查看详情: python3 scripts/operator.py {cat} {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("category", nargs="?")
    parser.add_argument("operator", nargs="?")
    parser.add_argument("--full", action="store_true", help="Print the full category manual")
    parser.add_argument("--search", metavar="KEYWORD", help="Search operators by keyword")
    args = parser.parse_args()
    files = {path.stem: path for path in sorted((ROOT / "operators").glob("*.md"))}
    if args.search is not None:
        if args.full or args.operator is not None:
            parser.error("--search 不能与 --full 或单个算子名同时使用")
        if args.category is not None and args.category not in files:
            parser.error(f"未知分类 {args.category}，可用分类为 {', '.join(files)}")
        try:
            search_operators(files, args.search, args.category)
        except ValueError as exc:
            parser.error(str(exc))
        return
    if args.category is None:
        if args.full or args.operator is not None:
            parser.error("未指定分类，请运行不带参数的命令查看第一层总览")
        print((ROOT / "operators.md").read_text(encoding="utf-8").strip())
        return
    if args.category not in files:
        parser.error(f"未知分类 {args.category}，可用分类为 {', '.join(files)}")
    text = files[args.category].read_text(encoding="utf-8")
    if args.full:
        if args.operator is not None:
            parser.error("--full 不能与单个算子名同时使用")
        print(text.strip())
        return
    intro, *sections = text.split("\n## ")
    ops = {block.splitlines()[0]: block.strip() for block in sections}
    if args.operator is None:
        print(intro.strip(), "可用算子：" + "、".join(ops), sep="\n\n")
    elif args.operator in ops:
        print(f"# {args.category}\n\n## {ops[args.operator]}")
    else:
        parser.error(f"{args.category} 可用算子为 {', '.join(ops)}")


if __name__ == "__main__":
    main()
