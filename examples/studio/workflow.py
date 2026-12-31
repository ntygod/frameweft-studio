"""python -B examples/studio/workflow.py [fw.exe] [new-proposal.fwp]"""
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "clients/python"))
from frameweft import TASK, Cli, Session


def main(exe=None, output=None):
    project = ROOT / "sample/海岸手记/headlines.fw"
    with Session(project, exe, window=(0, 30)) as session:
        hits = session.locate("晨 光", frame=14)
        if hits["total"] != 1 or not (hits["items"][0]["editable"] and hits["items"][0]["exact"]):
            raise SystemExit("请先在 Studio 确认第 14 帧的标题")
        hit = hits["items"][0]
        plan = dict(schema=TASK, requirements=dict(
            version=1, source="selection", scope=[0, 30], base=hits["base"],
            intent="只把首张标题的晨光改为晨雾",
            targets=[dict(id=hit["id"], range=hit["range"],
                          before=dict(text=hit["text"]), values=dict(text="晨 雾"))],
            checks=[dict(frame=14, expect="changed", area=[.04, .32, .36, .45])]))
        key = session.bind_task(plan)
        incomplete = session.review_task(key, dict(targets=[hit["id"]], ops=[]))
        print("初次检查", [i["code"] for i in incomplete["issues"]])
        if not any(i["code"] == "missed" for i in incomplete["issues"]):
            raise SystemExit("未复现漏改，停止")
        repaired = session.review_task(key)
        if not repaired["ok"]:
            raise SystemExit(repaired["issues"])
        draft = repaired["draft"]
        if session.frame(14, draft) == session.frame(14) or not session.review_task(key, draft=draft)["ok"]:
            raise SystemExit("请在 Studio 核对实际画面")
        print("草稿检查", repaired["spans"], "风险数", repaired["riskCount"])
    # Reuse the same requirements outside the limited session. Only an explicit
    # new output path writes a proposal.
    cli = Cli(project, exe)
    result = cli.workflow(plan, output)
    if not result["ok"] or (output and not cli.check(plan, output)["ok"]):
        raise SystemExit(result["issues"])
    print("重放通过", [(x["frame"], x["pixels"]) for x in result["samples"]])
    if output:
        print("待审提案", result["file"])


if __name__ == "__main__":
    main(*sys.argv[1:])
