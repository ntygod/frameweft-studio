"""Preview a recut. Pass --accept TOKEN and --output FILE to write a new project."""
import argparse
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", nargs="?")
    parser.add_argument("--accept", metavar="TOKEN")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if bool(args.accept) != bool(args.output):
        parser.error("保存时需同时提供 --accept 和 --output")
    scene = ROOT / "sample/海岸手记"
    old = scene / "mixed.fw"
    cli = Cli(scene / "recut.fw", args.exe)
    info = cli.recut(old)
    request = info["request"]
    request["decisions"] = {key: {"action": "inherit"} for key in info["suggested"]}
    for row in info["rows"]:
        if row["status"] == "deleted":
            request["decisions"][row["id"]] = {"action": "skip"}
    request.update(language={"locales": ["en-US", "zh-TW"]}, linkImages=True)
    result = cli.recut(old, request, output=args.output, accept=args.accept)
    trial = result["preview"]
    for item in trial["rows"]:
        print(item["status"], item["detail"], *(f'{e["locale"]} {e["status"]}' for e in item.get("language", [])))
    for a in trial["linkedImages"]:
        print("新引用", a["name"], a["width"], a["height"])
    print(trial["summary"])
    if args.output is None:
        print("请在预览中核对位置和补底。确认后可在原命令末尾加上")
        print("--accept", trial["token"], "--output edition.fw")
        return
    saved = Cli(args.output, args.exe)
    for lang in request["language"]["locales"]:
        for frame in (14, 44):
            report = saved.run("version-review", lang, "--filter", "graphic", "--frame", frame)
            print(lang, frame, report["evidence"]["targets"])


if __name__ == "__main__":
    main()
