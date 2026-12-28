"""Read an index, a single graph outline, or one chip section."""
import sys

# Keep the sibling operator.py out of argparse's standard-library imports.
if __name__ == "__main__" and not getattr(sys.flags, 'safe_path', False):
    del sys.path[0]

import argparse
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "references"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("graph", nargs="?")
    parser.add_argument("chip", nargs="?")
    args = parser.parse_args()
    if args.graph is None:
        print((ROOT / "chips.md").read_text(encoding="utf-8").strip())
        return
    files = {path.stem: path for path in (ROOT / "chips").glob("*.md")}
    if args.graph not in files:
        parser.error("未知图名，请运行不带参数的命令查看索引")
    text = files[args.graph].read_text(encoding="utf-8")
    intro, *sections = text.split("\n## ")
    steps = {block.splitlines()[0]: block.strip() for block in sections}
    if args.chip is None:
        print(intro.strip(), " → ".join(steps), sep="\n\n")
    elif args.chip in steps:
        print(f"# {args.graph}\n\n## {steps[args.chip]}")
    else:
        parser.error(f"{args.graph} 可用步骤为 {', '.join(steps)}")


if __name__ == "__main__":
    main()
