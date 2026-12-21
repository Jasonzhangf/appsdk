"""Read the Layer-1 operator overview, a category intro/full manual, or one operator section."""
import argparse
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "references"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("category", nargs="?")
    parser.add_argument("operator", nargs="?")
    parser.add_argument("--full", action="store_true", help="Print the full category manual")
    args = parser.parse_args()
    if args.category is None:
        if args.full or args.operator is not None:
            parser.error("未指定分类，请运行不带参数的命令查看第一层总览")
        print((ROOT / "operators.md").read_text(encoding="utf-8").strip())
        return
    files = {path.stem: path for path in sorted((ROOT / "operators").glob("*.md"))}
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
