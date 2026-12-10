"""Compatibility subset tests: fixtures use legacy ModelBox TOML/Graphviz syntax."""
import importlib.util
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
from legacy_mappings import MAPPINGS, audit_against_catalog

spec = importlib.util.spec_from_file_location("modelbox_legacy_import", ROOT / "scripts" / "legacy_import.py")
legacy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(legacy)


class LegacyImportTests(unittest.TestCase):
    def test_official_shape_toml_fixture_translates_known_cpu_flowunits(self):
        fixture = ROOT / "examples" / "legacy_modelbox_hello.toml"
        graph, report = legacy.convert_legacy(fixture.read_text(), fixture.name)
        self.assertEqual(graph["name"], "hello_legacy")
        self.assertEqual(len(graph["nodes"]), 4)
        self.assertEqual(len(graph["edges"]), 3)
        self.assertEqual(graph["nodes"][0]["unit"], "core.input")
        self.assertEqual(graph["nodes"][2]["config"]["prefix"], "ModelBox Rust says: ")
        self.assertEqual(graph["nodes"][3]["unit"], "core.output")
        self.assertEqual(graph["edges"][0], {"from": "input1.out", "to": "upper.in"})
        self.assertEqual(graph["edges"][-1], {"from": "prefix.out", "to": "output1.in"})
        self.assertEqual(report["migration_scope"], "cpu-text-subset")
        self.assertTrue(report["requires_runtime_validation"])

    def test_dot_fixture_is_equivalent_to_toml_fixture(self):
        dot = ROOT / "examples" / "legacy_modelbox_hello.dot"
        toml = ROOT / "examples" / "legacy_modelbox_hello.toml"
        graph_dot, _ = legacy.convert_legacy(dot.read_text(), dot.name)
        graph_toml, _ = legacy.convert_legacy(toml.read_text(), toml.name)
        self.assertEqual(graph_dot, graph_toml)

    def test_unknown_legacy_flowunit_fails_without_fake_runtime_mapping(self):
        dot = "digraph unsafe { input1[type=input]; model[type=flowunit, flowunit=yolo, device=cpu]; out1[type=output]; input1 -> model:in; model:out -> out1; }"
        with self.assertRaisesRegex(legacy.LegacyImportError, "unsupported legacy FlowUnit 'yolo'"):
            legacy.convert_legacy(dot, "unsafe.dot")

    def test_cuda_is_rejected_not_silently_downgraded(self):
        dot = "digraph gpu { input1[type=input]; x[type=flowunit,flowunit=text.uppercase,device=cuda]; out1[type=output]; input1 -> x:in; x:out -> out1; }"
        with self.assertRaisesRegex(legacy.LegacyImportError, "non-CPU device"):
            legacy.convert_legacy(dot, "gpu.dot")

    def test_graph_level_semantic_defaults_fail_closed(self):
        dot = "digraph gpu { node [device=cuda]; input1[type=input]; x[type=flowunit,flowunit=text.uppercase]; out1[type=output]; input1 -> x:in; x:out -> out1; }"
        with self.assertRaisesRegex(legacy.LegacyImportError, "graph-level default"):
            legacy.convert_legacy(dot, "gpu.dot")

    def test_graph_level_decorative_defaults_are_accepted(self):
        dot = 'digraph demo { node [shape=Mrecord, style=filled, label="frames"]; input1[type=input]; x[type=flowunit,flowunit=text.uppercase]; out1[type=output]; input1 -> x:in; x:out -> out1; }'
        graph, _ = legacy.convert_legacy(dot, "demo.dot")
        self.assertEqual(len(graph["nodes"]), 3)

    def test_preflight_and_normalize_report_semantic_graph_defaults(self):
        dot = "digraph gpu { node [device=cuda]; input1[type=input]; x[type=flowunit,flowunit=text.uppercase]; out1[type=output]; input1 -> x:in; x:out -> out1; }"
        report = legacy.analyze_legacy(dot, "gpu.dot")
        self.assertFalse(report["candidate_convertible"])
        self.assertIn(
            "unsupported_graph_defaults",
            {issue["code"] for issue in report["issues"]},
        )
        graph, report = legacy.normalize_legacy(dot, "gpu.dot")
        self.assertEqual(report["migration_status"], "blocked")
        self.assertIn(
            "unsupported_graph_defaults",
            {blocker["code"] for blocker in report["blockers"]},
        )
        self.assertEqual(len(graph["nodes"]), 3)

    def test_unknown_config_is_not_dropped(self):
        dot = "digraph untested { src[type=input]; x[type=flowunit,flowunit=text.uppercase,unsafe_option=1]; sink[type=output]; src -> x:in; x:out -> sink; }"
        with self.assertRaisesRegex(legacy.LegacyImportError, "unsupported FlowUnit options"):
            legacy.convert_legacy(dot, "untested.dot")

    def test_unsupported_subgraph_and_implicit_chain_are_rejected(self):
        for dot in (
            "digraph demo { subgraph cluster_a { x[type=input]; } }",
            "digraph demo { a[type=input]; b[type=output]; a -> b -> a; }",
        ):
            with self.subTest(dot=dot):
                with self.assertRaises(legacy.LegacyImportError):
                    legacy.convert_legacy(dot, "demo.dot")

    def test_multiline_comments_and_quoted_text_are_preserved(self):
        dot = """
        digraph demo {
            a[type=input] // input
            x[type=flowunit, flowunit=text.prefix, prefix="a // safe, literal"]
            z[type=output] # output
            a -> x:in
            x:out -> z
        }
        """
        graph, _ = legacy.convert_legacy(dot, "demo.dot")
        self.assertEqual(graph["nodes"][1]["config"]["prefix"], "a // safe, literal")

    def test_graph_document_rejects_nonempty_legacy_driver(self):
        text = '[driver]\ndir="/var/lib/modelbox/plugins"\n[graph]\nformat="graphviz"\ngraphconf="digraph x {}"\n'
        with self.assertRaisesRegex(legacy.LegacyImportError, "driver"):
            legacy.convert_legacy(text, "graph.toml")


    def test_preflight_collects_multiple_blockers_and_redacts_config_values(self):
        dot = """digraph demo {
          src[type=input]
          x[type=flowunit,flowunit=legacy_resize,device=cuda,secret="supersecret"]
          y[type=flowunit,flowunit=legacy_detector,device=ascend,token="hidden-token"]
          sink[type=output]
          src -> x:in
          x:out -> y:in
          y:out -> sink
        }"""
        report = legacy.analyze_legacy(dot, "legacy.dot")
        self.assertEqual(report["node_count"], 4)
        self.assertEqual(report["edge_count"], 3)
        self.assertFalse(report["candidate_convertible"])
        self.assertTrue(report["inspection_only"])
        self.assertEqual(
            {x["node_id"] for x in report["issues"] if x["code"] == "unmapped_flowunit"},
            {"x", "y"},
        )
        self.assertEqual(
            {x["node_id"] for x in report["issues"] if x["code"] == "device"},
            {"x", "y"},
        )
        self.assertNotIn("supersecret", str(report))
        self.assertNotIn("hidden-token", str(report))

    def test_preflight_marks_compatible_syntax_as_candidate_only(self):
        fixture = ROOT / "examples" / "legacy_modelbox_hello.toml"
        report = legacy.analyze_legacy(fixture.read_text(), fixture.name)
        self.assertTrue(report["candidate_convertible"])
        self.assertTrue(report["requires_runtime_validation"])
        self.assertEqual(report["issues"], [])

    def test_preflight_reports_custom_driver_without_exposing_path(self):
        toml = '[driver]\ndir="/secret/private/plugin"\n[graph]\nformat="graphviz"\ngraphconf="digraph demo {}"'
        report = legacy.analyze_legacy(toml, "legacy.toml")
        self.assertIn("custom_driver", {issue["code"] for issue in report["issues"]})
        self.assertNotIn("/secret/private/plugin", str(report))


    def test_reviewed_mapping_contract_ports_and_options_drive_conversion(self):
        self.assertEqual(
            {name: entry["rust_name"] for name, entry in MAPPINGS.items()},
            {
                "text.uppercase": "text.uppercase",
                "text.prefix": "text.prefix",
                "text.concat": "text.concat",
            },
        )
        self.assertEqual(MAPPINGS["text.concat"]["inputs"], {"left": "left", "right": "right"})
        self.assertEqual(MAPPINGS["text.prefix"]["options"]["prefix"]["rust_key"], "prefix")
        self.assertTrue(MAPPINGS["text.prefix"]["options"]["prefix"]["required"])

    def test_flowunit_concat_uses_explicit_mapping_and_preserves_fanin(self):
        dot = """digraph concat {
          source[type=input]
          left[type=flowunit,flowunit=text.uppercase]
          right[type=flowunit,flowunit=text.prefix,prefix="R: "]
          join[type=flowunit,flowunit=text.concat]
          result[type=output]
          source -> left:in
          source -> right:in
          left:out -> join:left
          right:out -> join:right
          join:out -> result
        }"""
        graph, report = legacy.convert_legacy(dot, "concat.dot")
        self.assertEqual(len(graph["edges"]), 5)
        self.assertIn({"from": "left.out", "to": "join.left"}, graph["edges"])
        self.assertIn({"from": "right.out", "to": "join.right"}, graph["edges"])
        self.assertEqual(report["mapping_schema_version"], 1)

    def test_actual_legacy_modelbox_units_remain_unmapped_without_semantic_evidence(self):
        for name in ("resize", "model_detect", "yolobox_post", "httpserver_sync_receive"):
            with self.subTest(name=name):
                dot = f"digraph sourcegraph {{ a[type=input]; b[type=flowunit,flowunit={name},device=cpu]; z[type=output]; a -> b:in; b:out -> z; }}"
                with self.assertRaisesRegex(legacy.LegacyImportError, "unsupported legacy FlowUnit"):
                    legacy.convert_legacy(dot, "modelbox.dot")

    def test_catalog_audit_rejects_ports_and_required_options_mismatches(self):
        catalog = [
            {"name": "text.uppercase", "is_source": False,
             "inputs": [{"name": "in", "data_type": "text"}],
             "outputs": [{"name": "out", "data_type": "text"}],
             "required_string_config_keys": []},
            {"name": "text.prefix", "is_source": False,
             "inputs": [{"name": "in", "data_type": "text"}],
             "outputs": [{"name": "out", "data_type": "text"}],
             "required_string_config_keys": ["prefix"]},
            {"name": "text.concat", "is_source": False,
             "inputs": [{"name": "left", "data_type": "text"}, {"name": "right", "data_type": "text"}],
             "outputs": [{"name": "out", "data_type": "text"}],
             "required_string_config_keys": []},
        ]
        self.assertEqual(audit_against_catalog(catalog), [])
        catalog[0]["outputs"][0]["name"] = "new_out"
        catalog[1]["required_string_config_keys"] = []
        failures = audit_against_catalog(catalog)
        self.assertTrue(any("outputs ports mismatch" in msg for msg in failures))
        self.assertTrue(any("required string configuration differs" in msg for msg in failures))

    def test_upstream_car_detection_normalizes_with_explicit_unsupported_report(self):
        fixture = ROOT / "examples" / "legacy_modelbox_car_detection.toml"
        graph, report = legacy.normalize_legacy(fixture.read_text(), fixture.name)
        self.assertEqual(report["migration_status"], "blocked")
        self.assertEqual(report["node_count"], 9)
        self.assertEqual(report["edge_count"], 9)
        self.assertEqual(graph["nodes"], [])
        self.assertEqual(graph["edges"], [])
        self.assertEqual(
            report["unmapped_flowunits"],
            sorted([
                "car_detect", "normalize", "packed_planar_transpose", "resize",
                "video_decoder", "video_demuxer", "video_encoder", "video_input",
                "yolox_post",
            ]),
        )
        self.assertEqual(len(report["unsupported_nodes"]), 9)
        node_blockers = [entry for entry in report["blockers"] if entry.get("node_id")]
        self.assertTrue(all(entry["code"] == "unmapped_flowunit" for entry in node_blockers))
        for edge in report["normalized_edges"]:
            self.assertEqual(edge["status"], "unsupported")
            self.assertIsNone(edge["resolved"])
        # No legacy name or configuration value is silently dropped or executed.
        self.assertFalse(report["candidate_convertible"])
        self.assertTrue(report["requires_runtime_validation"])

    def test_verbatim_upstream_file_normalizes_with_preamble_blockers(self):
        """上游原样文件（非空 [driver] dir + [flow] 段 + 构建占位符）也必须能规范化。"""
        fixture = ROOT / "examples" / "legacy_car_detection_upstream.toml"
        graph, report = legacy.normalize_legacy(fixture.read_text(), fixture.name)
        self.assertEqual(report["migration_status"], "blocked")
        self.assertEqual(report["node_count"], 9)
        self.assertEqual(report["edge_count"], 9)
        self.assertEqual(graph["nodes"], [])
        codes = {entry["code"] for entry in report["blockers"]}
        # 上游特有的两项前置阻塞必须显式报告，而不是抛错或静默丢弃
        self.assertIn("custom_driver", codes)
        self.assertIn("unsupported_flow_section", codes)
        self.assertIn("unmapped_flowunit", codes)
        self.assertFalse(report["candidate_convertible"])
        # 可执行路径仍然 fail-closed：同一文件走 convert 必须被拒绝
        with self.assertRaises(legacy.LegacyImportError):
            legacy.convert_legacy(fixture.read_text(), fixture.name)
        # 只读分析路径给出同样的结论
        analysis = legacy.analyze_legacy(fixture.read_text(), fixture.name)
        self.assertEqual(analysis["node_count"], 9)
        self.assertFalse(analysis["candidate_convertible"])
        self.assertTrue(any(i["code"] == "custom_driver" for i in analysis["issues"]))

    def test_native_graph_round_trip_is_lossless_for_reviewed_subset(self):
        fixture = ROOT / "examples" / "legacy_modelbox_hello.toml"
        graph, report = legacy.round_trip(fixture.read_text(), fixture.name)
        self.assertTrue(report["lossless"])
        self.assertEqual(report["differences"], [])
        self.assertEqual(report["round_trip_scope"], "native-graphspec-to-legacy-and-back")
        self.assertEqual(graph["nodes"][2]["config"]["prefix"], "ModelBox Rust says: ")
        self.assertEqual(graph["queue_capacity"], 16)

    def test_export_reimport_preserves_explicit_queue_capacity_and_config(self):
        graph = {
            "name": "queue_round_trip",
            "queue_capacity": 3,
            "nodes": [
                {"id": "source", "unit": "core.input"},
                {"id": "prefix", "unit": "text.prefix", "config": {"prefix": "R: "}},
                {"id": "result", "unit": "core.output"},
            ],
            "edges": [
                {"from": "source.out", "to": "prefix.in"},
                {"from": "prefix.out", "to": "result.in"},
            ],
        }
        imported, report = legacy.round_trip_graph(graph)
        self.assertTrue(report["lossless"])
        self.assertEqual(imported, graph)

    def test_export_rejects_unreviewed_unit_instead_of_silent_downgrade(self):
        graph = {
            "name": "blocked_export",
            "nodes": [{"id": "source", "unit": "buffer.input"}],
            "edges": [],
        }
        with self.assertRaisesRegex(legacy.LegacyImportError, "no reviewed legacy mapping"):
            legacy.export_legacy(graph)


if __name__ == "__main__":
    unittest.main()
