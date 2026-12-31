"""Build-time FP32 CPU alternative for the SAM 2.1 fp16 video export.
Run after tools/dev-vos.ps1. Only onnx and numpy are required here.
"""

from pathlib import Path
import sys
import onnx
import numpy as np
from onnx import TensorProto as T, numpy_helper as nh


def tensor(v):
    if v.data_type == T.FLOAT16:
        v.CopyFrom(nh.from_array(nh.to_array(v).astype(np.float32), v.name))


def expand(graph):
    for v in (*graph.input, *graph.output, *graph.value_info):
        a = v.type.tensor_type
        if a.elem_type == T.FLOAT16:
            a.elem_type = T.FLOAT
    for v in graph.initializer:
        tensor(v)
    for n in graph.node:
        for attr in n.attribute:
            if attr.type == attr.TENSOR:
                tensor(attr.t)
            if attr.type == attr.GRAPH:
                expand(attr.g)
            if n.op_type == "Cast" and attr.name == "to" and attr.i == T.FLOAT16:
                attr.i = T.FLOAT


def compile_step(path):
    # Fixed non-prompted step. Keep the features as inputs so they remain
    # reusable by another object. Intermediate attention and decoder results
    # no longer make a round trip through host memory.
    from onnx import compose, helper as h

    graphs = [
        compose.add_prefix(onnx.load(path / (name + ".onnx")), prefix).graph
        for name, prefix in [("memory_attention", "a/"), ("mask_decoder", "d/"), ("memory_encoder", "e/")]
    ]
    a, d, e = graphs
    names = {
        "a/current_vision_features": "current_vision_features",
        "a/current_vision_position_embeddings": "current_vision_position_embeddings",
        "a/memory": "memory",
        "a/memory_pos": "memory_pos",
        "d/feats0": "feats0",
        "d/feats1": "feats1",
        "e/feats2": "feats2",
        "d/feats2_cond": "a/conditioned_feats",
        "d/high_res_mask": "high_res_mask",
        "e/high_res_mask": "high_res_mask",
        "d/object_score_logits": "object_score_logits",
        "d/iou": "iou",
        "d/object_pointer": "object_pointer",
        "e/memory_tokens": "memory_tokens",
    }
    initial = [v for g in graphs for v in g.initializer]
    initial.extend(
        [
            nh.from_array(np.zeros([1, 1, 1, 2], np.float32), "d/input_points"),
            nh.from_array(np.full([1, 1, 1], -1, np.int32), "d/input_labels"),
            nh.from_array(np.array(0, np.float32), "e/binarize"),
            nh.from_array(np.array([1, 1], np.int64), "logit_size"),
        ]
    )
    inputs = [*a.input, d.input[0], d.input[1], e.input[0]]
    outputs = [v for v in d.output if v.name != "d/low_res_mask"] + [e.output[0]]
    for v in inputs + outputs:
        v.name = names.get(v.name, v.name)
    nodes = [
        *a.node,
        *d.node,
        h.make_node("Reshape", ["object_score_logits", "logit_size"], ["e/object_score_logits"]),
        *e.node,
    ]
    for node in nodes:
        for seq in (node.input, node.output):
            for i, k in enumerate(seq):
                seq[i] = names.get(k, k)
    out = h.make_model(
        h.make_graph(nodes, "frameweft_step", inputs, outputs, initial),
        opset_imports=[h.make_opsetid("", 17)],
        ir_version=8,
    )
    # Starting from external outputs discard unused temporaries and shape
    # estimates inherited from the variable point-count graph.
    used = {o.name for o in outputs}
    keep = []
    for node in reversed(out.graph.node):
        if any(k in used for k in node.output):
            used.update(node.input)
            keep.append(node)
    del out.graph.node[:]
    out.graph.node.extend(reversed(keep))
    for j in reversed(range(len(out.graph.initializer))):
        if out.graph.initializer[j].name not in used:
            del out.graph.initializer[j]
    onnx.checker.check_model(out)
    onnx.save(out, path / "step.onnx")
    print("step ONNX", len(keep))


def main(path):
    compile_step(path)
    if "--step-only" in sys.argv:
        return
    cpu = path / "cpu"
    cpu.mkdir(exist_ok=True)
    for name in ("vision_encoder", "mask_decoder", "memory_encoder", "pointer_tpos", "memory_attention"):
        model = onnx.load(path / (name + ".onnx"))
        expand(model.graph)
        onnx.checker.check_model(model)
        onnx.save(model, cpu / (name + ".onnx"))
        print(name, "FP32")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
