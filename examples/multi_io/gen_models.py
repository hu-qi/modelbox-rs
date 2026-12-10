import onnx
from onnx import helper, TensorProto

N = "N"
IR = 9  # ORT 2.0.0-rc.13 支持到 IR 13；onnx 1.23 默认写 14，需显式降级

def save(model, path):
    onnx.checker.check_model(model)
    onnx.save(model, path)
    print("wrote", path, "ir", model.ir_version)

def model(graph, name):
    m = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)], producer_name="pyoh-test")
    m.ir_version = IR
    return m

a = helper.make_tensor_value_info("a", TensorProto.FLOAT, [N])
b = helper.make_tensor_value_info("b", TensorProto.FLOAT, [N])
out = helper.make_tensor_value_info("sum", TensorProto.FLOAT, [N])
save(model(helper.make_graph([helper.make_node("Add", ["a", "b"], ["sum"])], "add2", [a, b], [out]), "add2"),
     "examples/multi_io/add2.onnx")

x = helper.make_tensor_value_info("x", TensorProto.FLOAT, [N, 2])
left = helper.make_tensor_value_info("left", TensorProto.FLOAT, [N, 1])
right = helper.make_tensor_value_info("right", TensorProto.FLOAT, [N, 1])
save(model(helper.make_graph([helper.make_node("Split", ["x"], ["left", "right"], axis=1)], "split2", [x], [left, right]), "split2"),
     "examples/multi_io/split2.onnx")

x2 = helper.make_tensor_value_info("x", TensorProto.FLOAT, [N])
idx = helper.make_tensor_value_info("idx", TensorProto.INT64, [])
save(model(helper.make_graph([helper.make_node("ArgMax", ["x"], ["idx"], axis=0, keepdims=0)], "argmax_i64", [x2], [idx]), "argmax_i64"),
     "examples/multi_io/argmax_i64.onnx")
