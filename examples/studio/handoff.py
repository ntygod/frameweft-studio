"""A local no-key round trip. Run with prepare, use the desktop, then run with check."""
import argparse
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import Cli, Session

BASE = ROOT / "sample/海岸手记/headlines.fw"
TASK_FILE = Path(__file__).with_name("headlines-task.json")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("step", choices=("prepare", "check"))
    parser.add_argument("folder", type=Path, help="A local folder for two new .fwp files")
    parser.add_argument("--fw", default=None, help="Path to fw or fw.exe")
    args = parser.parse_args()
    folder = args.folder.resolve()
    candidate = folder / "candidate.fwp"
    returned = folder / "checked.fwp"
    task = json.loads(TASK_FILE.read_bytes())
    cli = Cli(BASE, args.fw)
    if args.step == "prepare":
        folder.mkdir(parents=True, exist_ok=True)
        if candidate.exists() or returned.exists():
            raise SystemExit("请换一个新目录，保留上次的提案。")
        # The independent requirement says 潮 声. The candidate has a typo.
        a, b = task["requirements"]["targets"]
        ops = [dict(op="set", id=a["id"], values=a["values"]),
               dict(op="set", id=b["id"], values={"text": "潮 生"})]
        cli.run("propose", "-", candidate, data={"base": task["requirements"]["base"],
                "intent": "双标题初稿，等待桌面核对", "ops": ops})
        first = cli.check(task, candidate)
        if first["status"] != "blocked" or first["targets"][1]["state"] != "mismatch":
            raise SystemExit("未检出第三张标题的错字，停止。")
        print("已检出第三张的错字。用以下命令打开，在报告里修正并核对，再点「交还提案」。")
        app = Path(cli.exe).with_name("Frameweft.exe")
        print(subprocess.list2cmdline([str(app), str(BASE), "--task", str(TASK_FILE),
                                      "--proposal", str(candidate), "--return", str(returned)]))
        return

    if not returned.is_file():
        raise SystemExit("请在桌面核对后点「交还提案」，再运行 check。")
    original = cli.check(task, candidate)
    actual = cli.check(task, returned)
    with Session(BASE, args.fw, handoff=(TASK_FILE, returned)) as session:
        verified = session.review_handoff()
        if not actual["ok"] or not verified["ok"]:
            raise SystemExit({"CLI": actual["issues"], "MCP": verified["issues"], "risks": verified["risks"]})
        if not (original["requirementKey"] == actual["requirementKey"] == verified["requirementKey"]):
            raise SystemExit("要求已变化，请核对清单。")
        if original["ok"] or actual["targets"] != verified["targets"]:
            raise SystemExit("初稿或逐项目标不一致，请核对文件。")
        print("CLI 与 MCP 核对一致", verified["status"], "目标数", len(verified["targets"]),
              "抽查帧数", verified["uniqueFrames"])
        print("原工程未修改。仍需人工检查文字和画面质量。")


if __name__ == "__main__":
    main()
