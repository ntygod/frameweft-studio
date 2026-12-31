"""Local Frameweft client. Python 3.10+, no installed packages or model required."""
from __future__ import annotations

import base64
import json
import os
import queue
import subprocess
import threading
from pathlib import Path
from typing import Any

TASK = "frameweft.workflow/2"
VERSION = "2025-11-25"


class FrameweftError(RuntimeError):
    """A transport, authorization or host validation error."""


class Cli:
    """Each call opens the project on disk. Writes only to explicit new paths."""

    def __init__(self, project: str | Path, exe: str | Path | None = None):
        self.project = Path(project).resolve()
        self.exe = os.fspath(exe or os.environ.get("FRAMEWEFT_CLI", "fw"))

    def run(self, command: str, *args: str | Path, data: Any = None,
            timeout: float = 180, allow_partial: bool = False) -> Any:
        raw = json.dumps(data, ensure_ascii=False, allow_nan=False).encode() if data is not None else b""
        result = subprocess.run([self.exe, command, self.project, *map(str, args)],
                                input=raw, capture_output=True, timeout=timeout, check=False)
        report = command.startswith("workflow") or (command == "batch" and allow_partial)
        if result.returncode and not (report and result.returncode == 2):
            detail = (result.stderr or result.stdout).decode("utf-8", "replace")
            raise FrameweftError(detail.strip() or f"fw exited with {result.returncode}")
        return json.loads(result.stdout)

    def locate(self, query: str, frame: int | None = None, offset: int = 0) -> dict:
        args = ["--offset", str(offset)]
        if frame is not None:
            args.extend(("--frame", str(frame)))
        return self.run("locate", query, *args)

    def objects(self, appearance: str | None = None, scope: str = "appearance", *,
                frame: int | None = None, offset: int = 0) -> dict:
        args = [appearance, scope] if appearance is not None else []
        if frame is not None:
            args.extend(("--frame", str(frame)))
        return self.run("objects", *args, "--offset", str(offset))

    def object_pair(self, first: str, second: str) -> dict:
        return self.run("object-pair", first, second)

    def set_object_exclusion(self, first: str, second: str, *, base: str,
                             excluded: bool, output: str | Path) -> dict:
        """Save a local identity decision to a new project. Never expands a session."""
        return self.run("edit", "-", output, data=dict(op="setObjectExclusion", base=base,
                                                       ids=[first, second], excluded=excluded))

    def recut(self, previous: str | Path, request: dict | None = None, *,
              output: str | Path | None = None, accept: str | None = None,
              timeout: float = 600) -> dict:
        """Local two-project survey, trial or explicit save. The current project is the new cut."""
        if (output is None) != (accept is None):
            raise ValueError("Provide a new output and the preview token together")
        args = [] if output is None else [output, "--accept", accept]
        return self.run("recut", previous, "-", *args, data=request or {}, timeout=timeout)

    def recut_trials(self, previous: str | Path, requests: list[dict], *,
                     timeout: float = 600) -> list[dict]:
        """Compare alternatives on one new cut, returning ordered previews. No draft is saved."""
        return self.run("recut", previous, "-", data=requests, timeout=timeout)

    def recut_after(self, previous: str | Path, accepted: str | Path, receipt: dict, *,
                    timeout: float = 600) -> dict:
        """Survey the current hand-edited version against a saved recut and its receipt."""
        return self.run("recut", previous, "-", "--after", accepted, data=receipt, timeout=timeout)

    def review_span(self, appearance: str, text: str, *, base: str,
                    visit: int | None = None, interval: tuple[int, int] | None = None,
                    output: str | Path | None = None) -> dict:
        """Local-only. Preview or save one checked interval. A visit is a timeline frame."""
        if (visit is None) == (interval is None):
            raise ValueError("Specify either a visit frame or a timeline interval")
        command = dict(op="setTextSpan", base=base, id=appearance, text=text)
        command.update({"visit": visit} if visit is not None else {"range": interval})
        args = ["-"] if output is None else ["-", os.fspath(output)]
        return self.run("span-review", *args, data=command)

    def frames(self, frames: list[int], output: str | Path, *, width: int | None = None,
               base: str | None = None, original: bool = False, timeout: float = 180) -> dict:
        """Write one PNG per distinct frame to a new directory, returning the ordered manifest."""
        request = {"frames": frames, "width": width, "base": base, "original": original}
        return self.run("frames", "-", output, data=request, timeout=timeout)

    def surface(self, layer: str, frame: int, output: str | Path, *,
                mode: str = "result", bound: int = 960) -> dict:
        """Save a plane view. estimates labels the reference atlas, shotOcclusion the full shot."""
        return self.run("surface-view", layer, frame, output, mode, bound)

    def continuity(self, layer: str, *, timeout: float = 600) -> dict:
        """Inspect one source-space repair or surface before grading and higher layers."""
        return self.run("continuity", layer, timeout=timeout)

    def read_line(self, layer: str, frame: int, quad: list[list[float]]) -> dict:
        """Suggest a source line locally. Votes count variants of this frame only."""
        return self.run("read-line", layer, str(frame), "--quad", json.dumps(quad, allow_nan=False))

    def surface_map(self, layer: str, query: dict) -> dict:
        return self.run("surface-map", layer, "-", data=query)

    def audit_range(self, after: str | Path, start: int, end: int, *,
                    area: list[float] | None = None, timeout: float = 600) -> dict:
        """Compare every composed RGB frame in [start, end), optionally inside and outside a box."""
        return self.run("audit", after, "--range", str(start), str(end),
                        *map(str, area or ()), timeout=timeout)

    def audit_follow(self, after: str | Path, start: int, end: int, layer: str, *,
                     allowed: list[float], windows: list[list[float]], timeout: float = 600) -> dict:
        """Compare all changed pixels using the earlier layer's normalized, front-facing boxes."""
        return self.run("audit", after, "--range", str(start), str(end), "--follow", layer, "-",
                        data=dict(allowed=allowed, windows=windows), timeout=timeout)

    def candidates(self, query: str, *, sheet: str | Path | None = None,
                   reply: str | Path | None = None, sequence: str | Path | None = None,
                   **scope: Any) -> dict:
        """Search layers and the index, or give example={clip, t, search, quad} for local footage."""
        args = ["--sheet", str(sheet)] if sheet else []
        if sequence:
            args += ["--sequence", str(sequence)]
        if reply:
            args += ["--reply", str(reply)]
        return self.run("candidates", "-", *args, data=dict(query=query, **scope))

    def export_range(self, output: str | Path, start: int, end: int, *, crf: int = 18,
                     fast: bool = False, timeout: float = 600) -> dict:
        """Render [start, end) and its audio to a new file."""
        return self.run("export", output, str(crf), "--range", str(start), str(end),
                        *(["--fast"] if fast else []), timeout=timeout)

    def batch(self, folder: str | Path, table: str | Path = "-", *,
              rows: list[int] | None = None, retry: str | Path | None = None,
              editable: bool = False, quality: int = 18, fast: bool = False,
              timeout: float = 1800) -> list[dict]:
        """Render one-based rows. Inspect each error even when the call returned a report."""
        args = [str(table), str(folder), "--quality", str(quality)]
        if rows is not None:
            args.extend(("--rows", ",".join(map(str, rows))))
        if retry is not None:
            args.extend(("--retry", str(retry)))
        if editable:
            args.append("--editable")
        if fast:
            args.append("--fast")
        return self.run("batch", *args, timeout=timeout, allow_partial=True)

    def solve_plan(self, operation: dict) -> dict:
        """Read the possible effects of one local subject or reveal edit without solving."""
        return self.run("solve-plan", "-", data=operation)

    def inspect_result(self, layer: str, interval: tuple[int, int] | None = None) -> dict:
        """Rank possible artifacts using the source, erased background and composite."""
        return self.run("inspect-result", layer, *map(str, interval or ()), timeout=600)

    def repair_samples(self, layer: str, frame: int, output: str | Path) -> dict:
        """Write a source-space map of observations saved by a reveal solve."""
        return self.run("repair", layer, str(frame), output, "--samples")

    def workflow(self, plan: dict, output: str | Path | None = None, *,
                 repair: bool = False, for_review: bool = False, all_frames: bool = False) -> dict:
        """for_review permits writing a workflow/2 proposal with status review and ok=false."""
        args = ["-"]
        if output is not None:
            args.append(os.fspath(output))
        if repair:
            args.append("--repair")
        if for_review:
            args.append("--for-review")
        if all_frames:
            args.append("--all-frames")
        return self.run("workflow", *args, data=plan)

    def check(self, plan: dict, proposal: str | Path, groups: list[str] | None = None, *,
              all_frames: bool = False) -> dict:
        """all_frames checks the full scope (up to 512 frames)."""
        return self.run("workflow-check", "-", proposal, "all" if groups is None else ",".join(groups),
                        *(["--all-frames"] if all_frames else []), data=plan)


class Session:
    """Single-project stdio MCP client. Requests run sequentially.

    The process gets its time window and an optional outbox only at startup.
    A draft stays in memory unless submit_proposal is explicitly called.
    """

    def __init__(self, project: str | Path, exe: str | Path | None = None, *,
                 window: tuple[int, int] | None = None, outbox: str | Path | None = None,
                 handoff: tuple[str | Path, str | Path] | None = None, timeout: float = 180):
        args = [os.fspath(exe or os.environ.get("FRAMEWEFT_CLI", "fw")), "mcp", str(Path(project).resolve())]
        if window is not None:
            args.extend(("--range", str(window[0]), str(window[1])))
        if handoff is not None:
            if window is not None:
                raise ValueError("A scoped session cannot read a complete proposal")
            task, proposal = handoff
            args.extend(("--task", str(Path(task).resolve()), "--proposal", str(Path(proposal).resolve())))
        if outbox is not None:
            args.extend(("--outbox", str(Path(outbox).resolve())))
        self._id = 0
        self._timeout = timeout
        self._queue: queue.Queue[bytes] = queue.Queue()
        self._process = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                         stderr=subprocess.DEVNULL)
        self._reader = threading.Thread(target=self._read, daemon=True)
        self._reader.start()
        try:
            self.server = self._request("initialize", {
                "protocolVersion": VERSION, "capabilities": {},
                "clientInfo": {"name": "frameweft-python", "version": "1"},
            })
            if self.server["protocolVersion"] != VERSION:
                raise FrameweftError("Unsupported MCP version")
            self._write({"method": "notifications/initialized"})
        except BaseException:
            self.close()
            raise

    def _read(self):
        try:
            for line in self._process.stdout:
                self._queue.put(line)
        finally:
            self._queue.put(b"")

    def _write(self, params: dict):
        data = json.dumps({"jsonrpc": "2.0", **params}, ensure_ascii=False, allow_nan=False)
        line = (data + "\n").encode()
        if len(line) > 1_048_576:
            raise FrameweftError("MCP message exceeds 1 MiB")
        self._process.stdin.write(line)
        self._process.stdin.flush()

    def _request(self, method: str, params: dict) -> dict:
        self._id += 1
        self._write({"id": self._id, "method": method, "params": params})
        while True:
            try:
                line = self._queue.get(timeout=self._timeout)
            except queue.Empty:
                self.close()
                raise TimeoutError(method) from None
            if not line:
                raise FrameweftError("fw mcp closed the session")
            response = json.loads(line)
            if "id" not in response:
                continue
            if response["id"] != self._id or response.get("jsonrpc") != "2.0":
                raise FrameweftError("Mismatched response")
            if "error" in response:
                raise FrameweftError(response["error"]["message"])
            return response["result"]

    def tools(self) -> list[dict]:
        return self._request("tools/list", {})["tools"]

    def raw(self, name: str, **arguments) -> dict:
        result = self._request("tools/call", {"name": name, "arguments": arguments})
        if result.get("isError"):
            raise FrameweftError(result["content"][0]["text"])
        return result

    def call(self, name: str, **arguments) -> Any:
        result = self.raw(name, **arguments)
        return result.get("structuredContent", result)

    def locate(self, query: str, frame: int | None = None, offset: int = 0) -> dict:
        return self.call("locate_text", query=query, offset=offset, **({} if frame is None else {"frame": frame}))

    def objects(self, appearance: str | None = None, scope: str = "appearance", *,
                frame: int | None = None, offset: int = 0) -> dict:
        query = {"id": appearance, "scope": scope} if appearance is not None else {}
        return self.call("object_index", **query, offset=offset, **({} if frame is None else {"frame": frame}))

    def bind_task(self, task: dict) -> str:
        """Freeze the host's independent requirements. Do not include candidate edits."""
        return self.call("bind_task", task=task)["taskId"]

    def review_task(self, task_id: str, candidate: dict | None = None, *,
                    draft: str | None = None, groups: list[str] | None = None,
                    probes: list[int] | None = None, budget: int | None = None,
                    all_frames: bool = False) -> dict:
        values = dict(candidate=candidate, draft=draft, groups=groups, probes=probes, budget=budget,
                      allFrames=all_frames or None)
        return self.call("review_task", taskId=task_id, **{k: v for k, v in values.items() if v is not None})

    def review_handoff(self, groups: list[str] | None = None, *,
                       probes: list[int] | None = None, budget: int | None = None,
                       all_frames: bool = False) -> dict:
        """Check the host's (requirements, proposal) file pair. This never submits it."""
        values = dict(groups=groups, probes=probes, budget=budget, allFrames=all_frames or None)
        return self.call("review_handoff", **{k: v for k, v in values.items() if v is not None})

    def submit(self, draft: str) -> dict:
        """Write the full pending proposal once to the host's configured outbox."""
        return self.call("submit_proposal", draft=draft)

    def surface(self, layer: str, frame: int, draft: str | None = None, *,
                mode: str = "result") -> tuple[dict, bytes]:
        """Read a plane PNG and geometry. estimates counts native atlas pixels. shotOcclusion uses source space."""
        result = self.raw("surface_view", id=layer, frame=frame, mode=mode,
                          **({"draft": draft} if draft else {}))
        info, png = result["content"]
        return json.loads(info["text"]), base64.b64decode(png["data"], validate=True)

    def continuity(self, layer: str, draft: str | None = None) -> dict:
        return self.call("continuity", id=layer, **({"draft": draft} if draft else {}))

    def read_line(self, layer: str, frame: int, quad: list[list[float]], draft: str | None = None) -> dict:
        return self.call("read_line", id=layer, frame=frame, quad=quad, **({"draft": draft} if draft else {}))

    def surface_map(self, layer: str, query: dict, draft: str | None = None) -> dict:
        return self.call("surface_map", id=layer, query=query, **({"draft": draft} if draft else {}))

    def frame(self, frame: int, draft: str | None = None) -> bytes:
        result = self.raw("preview_frame", frame=frame, **({"draft": draft} if draft else {}))
        return base64.b64decode(result["content"][0]["data"], validate=True)

    def close(self):
        if not self._process.stdin.closed:
            self._process.stdin.close()
        try:
            self._process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            self._process.kill()
            self._process.wait()
        self._reader.join()
        self._process.stdout.close()

    def __enter__(self) -> Session:
        return self

    def __exit__(self, *_):
        self.close()
