"""Exercise the actual stdio pair and three-way merge against the scene fixture."""

import itertools
import json
from pathlib import Path
import subprocess as sp
from tempfile import TemporaryDirectory

root = Path(".ai-work/deep/sequence7")
base = root / "镜头手记.fw"
fw = Path(".ai-work/studio/target/release/fw.exe")
doc = json.loads(base.read_bytes())
proc = sp.Popen([fw, "mcp", base], stdin=sp.PIPE, stdout=sp.PIPE)
serial = itertools.count(1)


def rpc(name, params=None, reply=True):
    req = {"jsonrpc": "2.0", "method": name, "params": params or {}}
    if reply:
        req["id"] = next(serial)
    proc.stdin.write(json.dumps(req).encode() + b"\n")
    proc.stdin.flush()
    if reply:
        payload = json.loads(proc.stdout.readline())
        assert payload["id"] == req["id"] and "result" in payload, payload.get("error")
        return payload["result"]


def tool(name, **args):
    result = rpc("tools/call", dict(name=name, arguments=args))
    content = result["content"]
    assert not result.get("isError"), content[0]["text"]
    if name == "scene_index":
        assert (
            content[1]["type"] == "image"
            and content[1]["mimeType"] == "image/jpeg"
            and len(content[1]["data"]) > 8000
        )
    return json.loads(content[0]["text"])


try:
    rpc(
        "initialize",
        dict(protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "fixture", "version": "1"}),
    )
    rpc("notifications/initialized", reply=False)
    names = {row["name"] for row in rpc("tools/list")["tools"]}
    assert {"project_info", "scene_index", "draft_proposal", "audit_frame"} <= names
    info = tool("project_info")
    board = tool("scene_index")
    cuts = [x["start"] for x in board["shots"]]
    assert cuts == [0, 48, 100, 145, 206, 253]
    assert tool("scene_index", offset=3, limit=1)["shots"] == board["shots"][3:4]
    draft = tool(
        "draft_proposal",
        base=info["base"],
        intent="增加字幕",
        ops=[dict(op="caption", text="沿铁路线出发", t=145, len=61)],
    )
    samples = [tool("audit_frame", draft=draft["draft"], frame=t)["delta"]["pixels"] for t in [144, 180, 206]]
    assert samples[0] == samples[-1] == 0 and samples[1] > 0
finally:
    proc.stdin.close()
    proc.wait(timeout=10)
assert proc.returncode == 0
doc["clips"][0].update(volume=0.51, contrast=1.23)
args = dict(
    base=info["base"],
    intent="音量降低，添加解说字幕",
    ops=[
        dict(op="set", id=doc["clips"][0]["id"], values={"volume": 0.17}),
        dict(op="caption", text="外部提议", t=21, len=120),
    ],
)
proposal = root / "external.fwp"
if not proposal.exists():
    sp.run(
        [fw, "propose", base, "-", proposal], input=json.dumps(args).encode(), check=True, stdout=sp.DEVNULL
    )
with TemporaryDirectory(dir=root) as session:
    # Repoint relative fixture asset paths since current.fw lives one level deeper.
    for a in doc["assets"]:
        a["path"] = str((root / a["path"]).resolve())
    current = Path(session) / "current.fw"
    current.write_text(json.dumps(doc), encoding="utf-8")
    result = Path(session) / "merged.fw"
    merged = json.loads(sp.check_output([fw, "merge", base, proposal, current, "safe", result]))
    assert merged["selection"] == ["g2"] and "volume" in merged["groups"][0]["conflicts"], merged
    video, sub = json.loads(result.read_bytes())["clips"]
    assert [video["volume"], video["contrast"], sub["text"]] == [0.51, 1.23, "外部提议"]
print(
    json.dumps(
        {
            "cuts": cuts,
            "audit": samples,
            "selection": merged["selection"],
            "conflicts": merged["groups"][0]["conflicts"],
        }
    )
)
