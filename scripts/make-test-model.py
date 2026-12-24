#!/usr/bin/env python3
"""Make bricks/models/fixtures/mostly/mostly.onnx: the average of each colour.

Needs `pip install onnx`. Only run it to change the model."""
from pathlib import Path

import onnx
from onnx import TensorProto as T, helper as h

graph = h.make_graph(
    [
        h.make_node("GlobalAveragePool", ["image"], ["mean"]),
        h.make_node("Flatten", ["mean"], ["scores"]),
    ],
    "mostly",
    [h.make_tensor_value_info("image", T.FLOAT, [1, 3, 8, 8])],
    [h.make_tensor_value_info("scores", T.FLOAT, [1, 3])],
)
model = h.make_model(graph, opset_imports=[h.make_opsetid("", 13)], ir_version=8)
onnx.checker.check_model(model)
out = Path(__file__).parent.parent / "bricks/models/fixtures/mostly/mostly.onnx"
out.parent.mkdir(parents=True, exist_ok=True)
onnx.save(model, out)
