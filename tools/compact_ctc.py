"""Optional assembly only. Keep the official weights & softmax, return the
same argmax and max probability as the Rust decoder. Requires onnx 1.19.1.
"""

from pathlib import Path
import sys
import onnx
from onnx import helper as hp

path = Path(sys.argv[1])
model = onnx.load(path)
g = model.graph
assert len(g.output) == 1 and g.output[0].type.tensor_type.shape.dim[2].dim_value == 18710
source = g.output.pop().name
g.node.append(hp.make_node("ArgMax", [source], ["character"], axis=-1))
g.node.append(hp.make_node("ReduceMax", [source], ["confidence"], axes=[-1], keepdims=1))
g.output.extend(
    [
        hp.make_tensor_value_info("confidence", onnx.TensorProto.FLOAT, [None, None, 1]),
        hp.make_tensor_value_info("character", onnx.TensorProto.INT64, [None, None, 1]),
    ]
)
model.doc_string += "\nModified by Frameweft: appended per-step value and index reductions to PP-OCRv6."
onnx.checker.check_model(model)
onnx.save(model, path)
