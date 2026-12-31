"""Re-index the real and imaginary channels of a complex convolution.
The original 5-D interleave is not supported on all DirectML versions.
A channel permutation converts it into a 4-D concatenate and split.
Only used when preparing the model. No runtime Python dependency."""

from pathlib import Path
import sys, numpy as np, onnx
from onnx import numpy_helper as nh, helper as oh


def compile_lama(src, dest):
    model = onnx.load(src)
    g = model.graph
    weights = {t.name: t for t in g.initializer}
    nodes = {n.output[0]: n for n in g.node}
    rewritten = set()
    skip = set()
    replace = {}
    for n in g.node:
        if n.op_type != "Conv" or ".fu.conv_layer.weight" not in n.input[1]:
            continue
        res = nodes[n.input[0]]
        stack = nodes[res.input[0]]
        xs = [nodes[v] for v in stack.input]
        assert (
            res.op_type == "Reshape"
            and stack.op_type == "Concat"
            and len(xs) == 2
            and all(t.op_type == "Unsqueeze" for t in xs)
        )
        skip.update([stack.output[0], xs[0].output[0], xs[1].output[0]])
        replace[res.output[0]] = oh.make_node("Concat", [a.input[0] for a in xs], list(res.output), axis=1)
        relu = next(t for t in g.node if t.op_type == "Relu" and t.input[0] == n.output[0])
        restore = next(t for t in g.node if t.op_type == "Reshape" and t.input[0] == relu.output[0])
        halves = [t for t in g.node if t.op_type == "Gather" and t.input[0] == restore.output[0]]
        halves.sort(key=lambda t: int(nh.to_array(weights[t.input[1]])))
        assert len(halves) == 2
        skip.update([j.output[0] for j in halves])
        replace[restore.output[0]] = oh.make_node(
            "Split", [relu.output[0]], [t.output[0] for t in halves], axis=1, num_outputs=2
        )
        for tensor in n.input[1:]:
            if tensor in rewritten:
                continue
            raw = nh.to_array(weights[tensor])
            index = np.arange(raw.shape[0]).reshape(-1, 2).T.flatten()
            new = raw[index]
            if raw.ndim == 4:
                new = new[:, index, :, :]
            weights[tensor].CopyFrom(nh.from_array(new, tensor))
            rewritten.add(tensor)
    assert len(replace) == 72
    kept = [replace.get(n.output[0], n) for n in g.node if n.output[0] not in skip]
    used = {k for n in kept for k in n.input}
    init = [t for t in g.initializer if t.name in used]
    del g.initializer[:]
    g.initializer.extend(init)
    del g.node[:]
    g.node.extend(kept)
    del g.value_info[:]
    onnx.checker.check_model(model)
    onnx.save(model, dest)


if __name__ == "__main__":
    compile_lama(*sys.argv[1:])
