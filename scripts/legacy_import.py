"""Strict, limited legacy ModelBox DOT/TOML -> native Rust GraphSpec importer.

This is a compatibility subset, NOT full ModelBox Graphviz or driver support.
Unsupported constructs raise LegacyImportError rather than silently changing semantics.
"""
import json
import pathlib
import re
import tomllib

from legacy_mappings import MAPPINGS, KNOWN_UNMAPPED


class LegacyImportError(ValueError):
    pass


IDENT = r"[A-Za-z_][A-Za-z0-9_-]*"
DOT_HEAD = re.compile(r"^\s*digraph\s+(" + IDENT + r")\s*\{(.*)\}\s*$", re.S | re.I)
NODE = re.compile(r"^(" + IDENT + r")\s*\[(.*)\]\s*$", re.S)
GRAPH_DEFAULT = re.compile(r"^node\s*\[(.*)\]\s*$", re.S | re.I)
ENDPOINT = r"(" + IDENT + r")(?::(" + IDENT + r"))?"
EDGE = re.compile(r"^" + ENDPOINT + r"\s*->\s*" + ENDPOINT + r"$")
ATTRIBUTE = re.compile(r"^([A-Za-z_][\w-]*)\s*=\s*(.+)$", re.S)

# A graph-level `node [...]` default may only carry inert presentation keys.
# Any semantic default (device/deviceid/flowunit/config, ...) would change
# execution semantics and must fail closed instead of being silently dropped.
GRAPH_DEFAULT_DECORATIVE = frozenset({"shape", "style", "label"})

# Explicit migration allowlist. New native FlowUnits must be reviewed before
# being added; legacy CPU plugin ABI is not compatible with Rust FlowUnit.
UNITS = {
    name: (tuple(entry["inputs"]), tuple(entry["outputs"]), tuple(entry["options"]))
    for name, entry in MAPPINGS.items()
}


def _split(source, separators):
    """Split only outside quoted DOT strings and attribute brackets."""
    items, chunk, quote, escaped, depth = [], [], False, False, 0
    i = 0
    while i < len(source):
        char = source[i]
        if quote:
            chunk.append(char)
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == '"':
                quote = False
        elif char == '"':
            quote = True
            chunk.append(char)
        elif char == "[":
            depth += 1
            chunk.append(char)
        elif char == "]":
            depth -= 1
            if depth < 0:
                raise LegacyImportError("unmatched closing attribute bracket")
            chunk.append(char)
        elif (char == "#" or source[i:i+2] == "//") and depth == 0:
            while i < len(source) and source[i] not in "\r\n":
                i += 1
            continue
        elif char in separators and depth == 0:
            value = "".join(chunk).strip()
            if value:
                items.append(value)
            chunk = []
        else:
            chunk.append(char)
        i += 1
    if quote or depth != 0:
        raise LegacyImportError("unterminated DOT quoted value or attribute list")
    value = "".join(chunk).strip()
    if value:
        items.append(value)
    return items


def _parse_attrs(source):
    attrs = {}
    for item in _split(source, ","):
        match = ATTRIBUTE.fullmatch(item)
        if not match:
            raise LegacyImportError(f"unsupported DOT node attribute: {item}")
        key, value = match.groups()
        if key in attrs:
            raise LegacyImportError(f"duplicate attribute: {key}")
        value = value.strip()
        if value.startswith('"'):
            try:
                parsed = json.loads(value)
            except json.JSONDecodeError as error:
                raise LegacyImportError(f"invalid quoted attribute {key}: {error}") from error
            if not isinstance(parsed, str):
                raise LegacyImportError(f"attribute {key} must be a string")
            attrs[key] = parsed
        elif re.fullmatch(r"[A-Za-z0-9_.:/+-]+", value):
            attrs[key] = value
        else:
            raise LegacyImportError(f"unsupported unquoted attribute {key}: {value}")
    return attrs


def _graph_default_attrs(statement):
    match = GRAPH_DEFAULT.fullmatch(statement)
    if not match:
        raise LegacyImportError(f"unsupported DOT statement: {statement}")
    return _parse_attrs(match.group(1))


def _unsupported_graph_defaults(statement):
    attrs = _graph_default_attrs(statement)
    return sorted(set(attrs) - GRAPH_DEFAULT_DECORATIVE)


def _read_graph_text(text, filename):
    """Return the DOT text and an optional explicit queue_capacity."""
    if filename.lower().endswith(".dot"):
        return text, None
    if not filename.lower().endswith((".toml", ".conf")):
        raise LegacyImportError("expected a .dot, .toml or .conf ModelBox graph")
    try:
        document = tomllib.loads(text)
    except tomllib.TOMLDecodeError as error:
        raise LegacyImportError(f"invalid TOML: {error}") from error
    if not isinstance(document, dict) or set(document) - {"graph", "driver"}:
        raise LegacyImportError("only [graph] and an empty [driver] are supported")
    graph = document.get("graph")
    if not isinstance(graph, dict) or set(graph) - {"format", "graphconf", "queue_capacity"}:
        raise LegacyImportError("[graph] requires only format, graphconf and queue_capacity")
    if graph.get("format") != "graphviz" or not isinstance(graph.get("graphconf"), str):
        raise LegacyImportError("[graph] requires format=\"graphviz\" and string graphconf")
    capacity = graph.get("queue_capacity", None)
    if capacity is not None and (not isinstance(capacity, int) or isinstance(capacity, bool) or not 1 <= capacity <= 65536):
        raise LegacyImportError("[graph] queue_capacity must be an integer in 1..=65536")
    driver = document.get("driver", {})
    if not isinstance(driver, dict) or set(driver) - {"dir"} or driver.get("dir", "") != "":
        raise LegacyImportError("nonempty or custom legacy driver configuration is unsupported")
    return graph["graphconf"], capacity


def _read_graph_text_lenient(text, filename):
    """Like `_read_graph_text`, but reports section/driver problems instead of failing.

    Used by `normalize_legacy` only: the goal there is to represent **every**
    declaration of a real-world legacy graph (e.g. the upstream car_detection
    demo) and surface explicit blockers. The executable path stays strict.
    """
    issues = []
    if filename.lower().endswith(".dot"):
        return text, None, issues
    if not filename.lower().endswith((".toml", ".conf")):
        raise LegacyImportError("expected a .dot, .toml or .conf ModelBox graph")
    try:
        document = tomllib.loads(text)
    except tomllib.TOMLDecodeError as error:
        raise LegacyImportError(f"invalid TOML: {error}") from error
    if not isinstance(document, dict):
        raise LegacyImportError("legacy TOML must decode to a table")
    extra_sections = sorted(set(document) - {"graph", "driver", "flow"})
    if extra_sections:
        issues.append({
            "node_id": None,
            "code": "unsupported_sections",
            "detail": f"additional TOML sections: {extra_sections}",
        })
    graph = document.get("graph")
    if not isinstance(graph, dict) or set(graph) - {"format", "graphconf", "queue_capacity"}:
        raise LegacyImportError("[graph] requires only format, graphconf and queue_capacity")
    if graph.get("format") != "graphviz" or not isinstance(graph.get("graphconf"), str):
        raise LegacyImportError('[graph] requires format="graphviz" and string graphconf')
    capacity = graph.get("queue_capacity", None)
    if capacity is not None and (not isinstance(capacity, int) or isinstance(capacity, bool) or not 1 <= capacity <= 65536):
        raise LegacyImportError("[graph] queue_capacity must be an integer in 1..=65536")
    driver = document.get("driver", {})
    if not isinstance(driver, dict):
        raise LegacyImportError("[driver] must be a table")
    if set(driver) - {"dir"}:
        issues.append({
            "node_id": None,
            "code": "custom_driver",
            "detail": f"unsupported [driver] keys: {sorted(set(driver) - {'dir'})}",
        })
    if driver.get("dir", "") != "":
        issues.append({
            "node_id": None,
            "code": "custom_driver",
            "detail": "external driver directory requires native implementation",
        })
    if document.get("flow"):
        issues.append({
            "node_id": None,
            "code": "unsupported_flow_section",
            "detail": "the legacy [flow] description section carries no graph semantics and is ignored",
        })
    return graph["graphconf"], capacity, issues


def convert_legacy(text, filename):
    if not isinstance(text, str) or len(text.encode("utf-8")) > 128 * 1024:
        raise LegacyImportError("legacy graph must be a UTF-8 text document up to 128 KiB")
    source, capacity = _read_graph_text(text, filename)
    match = DOT_HEAD.fullmatch(source)
    if not match:
        raise LegacyImportError("expected simple 'digraph NAME { ... }' (no subgraphs)")
    name, body = match.groups()
    records = _split(body, ";\n\r")
    nodes = {}
    node_contracts = {}
    edges = []
    for statement in records:
        if GRAPH_DEFAULT.fullmatch(statement):
            unsupported = _unsupported_graph_defaults(statement)
            if unsupported:
                raise LegacyImportError(
                    f"graph-level default node attributes carry semantics: {unsupported}"
                )
            continue
        if "->" in statement:
            match_edge = EDGE.fullmatch(statement)
            if not match_edge:
                raise LegacyImportError(f"unsupported DOT edge: {statement}")
            edges.append(match_edge.groups())
            continue
        match_node = NODE.fullmatch(statement)
        if not match_node:
            raise LegacyImportError(f"unsupported DOT statement: {statement}")
        node_id, attr_text = match_node.groups()
        if node_id in nodes:
            raise LegacyImportError(f"duplicate node: {node_id}")
        attrs = _parse_attrs(attr_text)
        kind = attrs.pop("type", None)
        if kind == "input":
            if attrs:
                raise LegacyImportError(f"unsupported input settings at {node_id}: {sorted(attrs)}")
            unit, config = "core.input", {}
        elif kind == "output":
            if attrs:
                raise LegacyImportError(f"unsupported output settings at {node_id}: {sorted(attrs)}")
            unit, config = "core.output", {}
        elif kind == "flowunit":
            legacy_unit = attrs.pop("flowunit", None)
            mapping = MAPPINGS.get(legacy_unit)
            if mapping is None:
                hint = KNOWN_UNMAPPED.get(legacy_unit)
                reason = "known legacy operator needs a separate Rust implementation" if hint else "no reviewed Rust mapping"
                raise LegacyImportError(
                    f"unsupported legacy FlowUnit {legacy_unit!r} at {node_id}: {reason}"
                )
            if attrs.pop("device", "cpu") != mapping["device"]:
                raise LegacyImportError(f"non-CPU device at node {node_id} is unsupported")
            if attrs.pop("deviceid", "0") != "0":
                raise LegacyImportError(f"nonzero deviceid at {node_id} is unsupported")
            options = mapping["options"]
            allowed = set(options)
            if set(attrs) - allowed:
                raise LegacyImportError(
                    f"unsupported FlowUnit options at {node_id}: {sorted(set(attrs) - allowed)}"
                )
            required = {key for key, value in options.items() if value["required"]}
            if required - set(attrs):
                raise LegacyImportError(f"missing required options at {node_id}: {sorted(required - set(attrs))}")
            config = {spec["rust_key"]: attrs[key] for key, spec in options.items() if key in attrs}
            unit = mapping["rust_name"]
            node_contracts[node_id] = mapping
        else:
            raise LegacyImportError(f"unsupported or missing node type at {node_id}: {kind!r}")
        nodes[node_id] = {"id": node_id, "unit": unit, **({"config": config} if config else {})}
    if not nodes or not edges:
        raise LegacyImportError("legacy graph needs declared nodes and explicit edges")
    compiled_edges = []
    for from_id, from_port, to_id, to_port in edges:
        if from_id not in nodes or to_id not in nodes:
            raise LegacyImportError(f"edge references undeclared node: {from_id} -> {to_id}")
        source_unit, dest_unit = nodes[from_id]["unit"], nodes[to_id]["unit"]
        if source_unit == "core.output" or dest_unit == "core.input":
            raise LegacyImportError(f"reversed input/output direction: {from_id} -> {to_id}")
        source_map = {"out": "out"} if source_unit == "core.input" else node_contracts[from_id]["outputs"]
        target_map = {"in": "in"} if dest_unit == "core.output" else node_contracts[to_id]["inputs"]
        source_ports = tuple(source_map)
        target_ports = tuple(target_map)
        if from_port is None:
            if len(source_ports) != 1:
                raise LegacyImportError(f"explicit source port required at {from_id}")
            from_port = source_ports[0]
        if to_port is None:
            if len(target_ports) != 1:
                raise LegacyImportError(f"explicit destination port required at {to_id}")
            to_port = target_ports[0]
        if from_port not in source_ports or to_port not in target_ports:
            raise LegacyImportError(
                f"unsupported edge ports {from_id}:{from_port} -> {to_id}:{to_port}"
            )
        compiled_edges.append({
            "from": f"{from_id}.{source_map[from_port]}",
            "to": f"{to_id}.{target_map[to_port]}",
        })
    graph = {
        "name": name,
        "queue_capacity": capacity if capacity is not None else 16,
        "nodes": list(nodes.values()),
        "edges": compiled_edges,
    }
    return graph, {
        "source_format": "modelbox-graphviz",
        "migration_scope": "cpu-text-subset",
        "mapping_schema_version": 1,
        "mapped_flowunits": sorted({node["unit"] for node in nodes.values() if node["unit"] not in ("core.input", "core.output")}),
        "node_count": len(nodes),
        "edge_count": len(compiled_edges),
        "requires_runtime_validation": True,
        "notes": [
            "No legacy plugin or device drivers are loaded.",
            "ModelBox Rust currently supports one source and acyclic graphs.",
            "The Rust Runtime must validate ports, types, configs and graph topology before use.",
        ],
    }


def analyze_legacy(text, filename):
    """Read-only discovery of migration blockers; no driver/FlowUnit execution.

    The report deliberately contains node IDs and option NAMES only; it never
    echoes configuration values, which may contain credentials or URLs.
    """
    issues = []
    nodes = []
    edges = []
    graph_text = None

    def issue(code, detail, node_id=None):
        if len(issues) < 100:
            entry = {"code": code, "detail": detail}
            if node_id is not None:
                entry["node_id"] = node_id
            if entry not in issues:
                issues.append(entry)

    if not isinstance(text, str) or len(text.encode("utf-8")) > 128 * 1024:
        raise LegacyImportError("legacy graph must be UTF-8 text up to 128 KiB")
    if filename.lower().endswith(".dot"):
        graph_text = text
    elif filename.lower().endswith((".toml", ".conf")):
        try:
            doc = tomllib.loads(text)
        except tomllib.TOMLDecodeError as error:
            raise LegacyImportError(f"invalid TOML: {error}") from error
        other_sections = sorted(set(doc) - {"graph", "driver"})
        if other_sections:
            issue("unsupported_sections", f"additional TOML sections: {other_sections}")
        driver = doc.get("driver", {})
        if not isinstance(driver, dict) or set(driver) - {"dir"} or driver.get("dir", "") != "":
            issue("custom_driver", "external driver configuration requires native implementation")
        graph = doc.get("graph", {})
        if not isinstance(graph, dict):
            issue("invalid_graph_section", "expected [graph] table")
        else:
            extra_keys = sorted(set(graph) - {"format", "graphconf", "queue_capacity"})
            if extra_keys:
                issue("unsupported_graph_options", f"additional graph option names: {extra_keys}")
            capacity = graph.get("queue_capacity")
            if capacity is not None and (
                not isinstance(capacity, int)
                or isinstance(capacity, bool)
                or not 1 <= capacity <= 65536
            ):
                issue("invalid_queue_capacity", "queue_capacity must be an integer in 1..=65536")
            if graph.get("format") != "graphviz":
                issue("unsupported_graph_format", 'expected format="graphviz"')
            graph_text = graph.get("graphconf")
    else:
        raise LegacyImportError("expected .dot, .toml or .conf")

    if not isinstance(graph_text, str):
        issue("missing_graphconf", "[graph].graphconf must contain DOT text")
    else:
        match = DOT_HEAD.fullmatch(graph_text)
        if not match:
            issue("unsupported_dot", "expected simple digraph NAME { ... } without subgraphs")
        else:
            try:
                statements = _split(match.group(2), ";\n\r")
            except LegacyImportError:
                statements = []
                issue("dot_syntax", "malformed DOT statement delimiters or quoting")
            seen = set()
            for statement in statements:
                if GRAPH_DEFAULT.fullmatch(statement):
                    try:
                        unsupported = _unsupported_graph_defaults(statement)
                    except LegacyImportError as error:
                        issue("unsupported_graph_defaults", str(error))
                        continue
                    if unsupported:
                        issue(
                            "unsupported_graph_defaults",
                            f"graph-level default node attributes carry semantics: {unsupported}",
                        )
                    continue
                if "->" in statement:
                    match_edge = EDGE.fullmatch(statement)
                    if not match_edge:
                        issue("unsupported_edge", "edge must be a simple from:port -> to:port")
                    else:
                        from_id, from_port, to_id, to_port = match_edge.groups()
                        edges.append({"from": from_id, "to": to_id})
                    continue
                match_node = NODE.fullmatch(statement)
                if not match_node:
                    issue("unsupported_statement", "DOT statement outside the supported node/edge subset")
                    continue
                node_id, raw_attrs = match_node.groups()
                if node_id in seen:
                    issue("duplicate_node", "duplicate node declaration", node_id)
                seen.add(node_id)
                try:
                    attrs = _parse_attrs(raw_attrs)
                except LegacyImportError:
                    issue("unsupported_attrs", "invalid or unsupported node attribute format", node_id)
                    continue
                kind = attrs.get("type")
                unit = attrs.get("flowunit") if kind == "flowunit" else (
                    "core.input" if kind == "input" else "core.output" if kind == "output" else None
                )
                device = attrs.get("device", "cpu")
                nodes.append({
                    "id": node_id, "type": kind, "flowunit": unit, "device": device,
                    "mapping_status": "reviewed_fixture_subset" if unit in MAPPINGS else "requires_rust_implementation",
                    "rust_unit": MAPPINGS[unit]["rust_name"] if unit in MAPPINGS else None,
                })
                if kind not in ("input", "output", "flowunit"):
                    issue("node_type", "unsupported node type", node_id)
                elif kind == "flowunit":
                    if unit not in UNITS:
                        issue("unmapped_flowunit", f"no compatible Rust FlowUnit mapping for {unit!r}", node_id)
                    if device != "cpu" or attrs.get("deviceid", "0") != "0":
                        issue("device", "non-CPU or nonzero-deviceid driver unsupported", node_id)
                    allowed = {"type", "flowunit", "device", "deviceid"}
                    if unit in UNITS:
                        allowed.update(UNITS[unit][2])
                        missing = sorted(set(UNITS[unit][2]) - set(attrs))
                        if missing:
                            issue("missing_config", f"required option names: {missing}", node_id)
                    extra = sorted(set(attrs) - allowed)
                    if extra:
                        issue("unmapped_options", f"unsupported option names: {extra}", node_id)
                elif set(attrs) != {"type"}:
                    issue("node_options", "input/output supports only type", node_id)
            declared = {node["id"] for node in nodes}
            for edge in edges:
                if edge["from"] not in declared or edge["to"] not in declared:
                    issue("undeclared_endpoint", "edge references undeclared node")

    # This strict converter is the final syntactic gate. Even a clean report
    # remains only a candidate: Rust Runtime validation is still required.
    if not issues:
        try:
            convert_legacy(text, filename)
        except LegacyImportError as error:
            issue("unsupported_semantics", "DOT structure, edge ports or graph settings exceed the supported migration subset")
    return {
        "source_format": "modelbox-graphviz",
        "node_count": len(nodes),
        "edge_count": len(edges),
        "nodes": nodes[:100],
        "issues": issues,
        "candidate_convertible": len(issues) == 0,
        "requires_runtime_validation": True,
        "inspection_only": True,
    }


_RUST_TO_LEGACY = {entry["rust_name"]: entry for entry in MAPPINGS.values()}


def normalize_legacy(text, filename):
    """Parse a legacy graph into a normalized intermediate representation.

    Never silently drops a declaration: every node and edge is represented and
    unmapped FlowUnits become explicit per-node blockers. The returned native
    GraphSpec is a *partial* graph for the mapped subset only and still needs
    Rust validation.
    """
    if not isinstance(text, str) or len(text.encode("utf-8")) > 128 * 1024:
        raise LegacyImportError("legacy graph must be a UTF-8 text document up to 128 KiB")
    source, capacity, preamble_blockers = _read_graph_text_lenient(text, filename)
    match = DOT_HEAD.fullmatch(source)
    if not match:
        raise LegacyImportError("expected simple 'digraph NAME { ... }' (no subgraphs)")
    name, body = match.groups()

    declarations = {}
    raw_edges = []
    graph_defaults = []
    graph_default_blockers = []
    for statement in _split(body, ";\n\r"):
        if GRAPH_DEFAULT.fullmatch(statement):
            unsupported = _unsupported_graph_defaults(statement)
            if unsupported:
                graph_default_blockers.append({
                    "node_id": None,
                    "code": "unsupported_graph_defaults",
                    "detail": f"graph-level default node attributes carry semantics: {unsupported}",
                })
            else:
                graph_defaults.append(statement)
            continue
        if "->" in statement:
            match_edge = EDGE.fullmatch(statement)
            if not match_edge:
                raise LegacyImportError(f"unsupported DOT edge: {statement}")
            raw_edges.append(match_edge.groups())
            continue
        match_node = NODE.fullmatch(statement)
        if not match_node:
            raise LegacyImportError(f"unsupported DOT statement: {statement}")
        node_id, attr_text = match_node.groups()
        if node_id in declarations:
            raise LegacyImportError(f"duplicate node: {node_id}")
        declarations[node_id] = _parse_attrs(attr_text)

    if not declarations or not raw_edges:
        raise LegacyImportError("legacy graph needs declared nodes and explicit edges")

    normalized = {}
    blockers = list(preamble_blockers) + list(graph_default_blockers)
    for node_id, attrs in declarations.items():
        kind = attrs.get("type")
        device = attrs.get("device", "cpu")
        node = {
            "id": node_id,
            "legacy_type": kind,
            "legacy_unit": None,
            "device": device,
            "status": "unsupported",
            "unit": None,
            "config": None,
            "option_names": sorted(key for key in attrs if key not in ("type", "flowunit", "device", "deviceid")),
        }
        reasons = []
        if kind == "input":
            if attrs.keys() - {"type"}:
                reasons.append(("unsupported_input_options", "input accepts only type"))
            else:
                node["status"], node["unit"] = "mapped", "core.input"
        elif kind == "output":
            if attrs.keys() - {"type"}:
                reasons.append(("unsupported_output_options", "output accepts only type"))
            else:
                node["status"], node["unit"] = "mapped", "core.output"
        elif kind == "flowunit":
            legacy_unit = attrs.get("flowunit")
            node["legacy_unit"] = legacy_unit
            mapping = MAPPINGS.get(legacy_unit)
            if mapping is None:
                known = KNOWN_UNMAPPED.get(legacy_unit)
                detail = (
                    f"legacy FlowUnit {legacy_unit!r} is a known operator without a reviewed Rust implementation"
                    if known
                    else f"legacy FlowUnit {legacy_unit!r} has no reviewed Rust mapping"
                )
                reasons.append(("unmapped_flowunit", detail))
            else:
                if device != mapping["device"]:
                    reasons.append(("non_cpu_device", f"device {device!r} is outside the CPU-text subset"))
                if attrs.get("deviceid", "0") != "0":
                    reasons.append(("nonzero_deviceid", "nonzero deviceid is unsupported"))
                options = mapping["options"]
                extra = sorted(set(attrs) - {"type", "flowunit", "device", "deviceid"} - set(options))
                if extra:
                    reasons.append(("unsupported_options", f"unsupported option names: {extra}"))
                missing = sorted({key for key, spec in options.items() if spec["required"]} - set(attrs))
                if missing:
                    reasons.append(("missing_required_config", f"missing required option names: {missing}"))
                if not reasons:
                    node["status"], node["unit"] = "mapped", mapping["rust_name"]
                    config = {spec["rust_key"]: attrs[key] for key, spec in options.items() if key in attrs}
                    if config:
                        node["config"] = config
        else:
            reasons.append(("node_type", f"unsupported or missing node type {kind!r}"))
        node["blockers"] = [code for code, _ in reasons]
        for code, detail in reasons:
            blockers.append({"node_id": node_id, "code": code, "detail": detail})
        normalized[node_id] = node

    normalized_edges = []
    subset_edges = []
    for from_id, from_port, to_id, to_port in raw_edges:
        if from_id not in normalized or to_id not in normalized:
            raise LegacyImportError(f"edge references undeclared node: {from_id} -> {to_id}")
        source_node, target_node = normalized[from_id], normalized[to_id]
        declared_port = None
        mapped = source_node["status"] == "mapped" and target_node["status"] == "mapped"
        if mapped and (source_node["unit"] == "core.output" or target_node["unit"] == "core.input"):
            mapped = False
            blockers.append({
                "node_id": None,
                "code": "reversed_direction",
                "detail": f"edge {from_id} -> {to_id} reaches an input from an output or vice versa",
            })
        if mapped:
            source_map = {"out": "out"} if source_node["unit"] == "core.input" else MAPPINGS[source_node["legacy_unit"]]["outputs"]
            target_map = {"in": "in"} if target_node["unit"] == "core.output" else MAPPINGS[target_node["legacy_unit"]]["inputs"]
            if from_port is None:
                if len(source_map) != 1:
                    mapped = False
                else:
                    from_port = next(iter(source_map))
            if to_port is None:
                if len(target_map) != 1:
                    mapped = False
                else:
                    to_port = next(iter(target_map))
            if not (mapped and from_port in source_map and to_port in target_map):
                mapped = False
                blockers.append({
                    "node_id": None,
                    "code": "unsupported_edge_ports",
                    "detail": f"edge {from_id}:{from_port} -> {to_id}:{to_port} does not match reviewed ports",
                })
            else:
                declared_port = (
                    f"{from_id}.{source_map[from_port]}",
                    f"{to_id}.{target_map[to_port]}",
                )
        normalized_edges.append({
            "from": from_id,
            "to": to_id,
            "from_port": from_port,
            "to_port": to_port,
            "status": "mapped" if mapped else "unsupported",
            "resolved": declared_port,
        })
        if mapped:
            subset_edges.append({"from": declared_port[0], "to": declared_port[1]})

    graph = {
        "name": name,
        "queue_capacity": capacity if capacity is not None else 16,
        "nodes": [
            {"id": node["id"], "unit": node["unit"], **({"config": node["config"]} if node["config"] else {})}
            for node in normalized.values()
            if node["status"] == "mapped"
        ],
        "edges": subset_edges,
    }
    unsupported_nodes = sorted({entry["node_id"] for entry in blockers if entry["node_id"]})
    mapped_nodes = [node["id"] for node in normalized.values() if node["status"] == "mapped"]
    report = {
        "source_format": "modelbox-graphviz",
        "migration_status": "ready" if not blockers else "blocked",
        "mapping_schema_version": 1,
        "node_count": len(normalized),
        "edge_count": len(normalized_edges),
        "mapped_nodes": mapped_nodes,
        "unsupported_nodes": unsupported_nodes,
        "blockers": blockers[:200],
        "unmapped_flowunits": sorted({
            node["legacy_unit"] for node in normalized.values()
            if node["status"] != "mapped" and node["legacy_unit"]
        }),
        "device_types": sorted({node["device"] for node in normalized.values()}),
        "graph_defaults_ignored": graph_defaults,
        "normalized_nodes": list(normalized.values()),
        "normalized_edges": normalized_edges,
        "candidate_convertible": not blockers,
        "requires_runtime_validation": True,
        "notes": [
            "Normalized representation only; no legacy plugin or device driver runs.",
            "The partial native graph contains only reviewed CPU-text mappings.",
            "Native Rust validate remains the authoritative topology/port/type gate.",
            "Video decode, model inference and video encode are NOT implemented.",
        ],
    }
    return graph, report


def export_legacy(graph):
    """Export a native GraphSpec as legacy TOML + DOT for the reviewed subset."""
    if not isinstance(graph, dict):
        raise LegacyImportError("graph must be a JSON object")
    name = graph.get("name")
    nodes = graph.get("nodes")
    edges = graph.get("edges")
    if not isinstance(name, str) or not re.fullmatch(IDENT, name):
        raise LegacyImportError("graph name must be a simple identifier")
    if not isinstance(nodes, list) or not isinstance(edges, list):
        raise LegacyImportError("graph requires nodes and edges arrays")
    capacity = graph.get("queue_capacity", 16)
    if not isinstance(capacity, int) or isinstance(capacity, bool) or not 1 <= capacity <= 65536:
        raise LegacyImportError("queue_capacity must be an integer in 1..=65536")

    declared = {}
    node_lines = []
    for node in nodes:
        if not isinstance(node, dict):
            raise LegacyImportError("node must be an object")
        node_id, unit = node.get("id"), node.get("unit")
        if not isinstance(node_id, str) or not re.fullmatch(IDENT, node_id):
            raise LegacyImportError("node id must be a simple identifier")
        if node_id in declared:
            raise LegacyImportError(f"duplicate node: {node_id}")
        config = node.get("config")
        if unit == "core.input":
            if config not in (None, {}):
                raise LegacyImportError("core.input does not accept config")
            node_lines.append(f"  {node_id}[type=input]")
            declared[node_id] = ("core.input", None)
            continue
        if unit == "core.output":
            if config not in (None, {}):
                raise LegacyImportError("core.output does not accept config")
            node_lines.append(f"  {node_id}[type=output]")
            declared[node_id] = ("core.output", None)
            continue
        mapping = _RUST_TO_LEGACY.get(unit)
        if mapping is None:
            raise LegacyImportError(f"flowunit {unit!r} has no reviewed legacy mapping")
        attrs = ["type=flowunit", f"flowunit={mapping['legacy_name']}", "device=cpu", "deviceid=0"]
        if config not in (None, {}):
            if not isinstance(config, dict):
                raise LegacyImportError(f"config at {node_id} must be an object or null")
            for rust_key, value in config.items():
                option = next(
                    (key for key, spec in mapping["options"].items() if spec["rust_key"] == rust_key),
                    None,
                )
                if option is None:
                    raise LegacyImportError(f"config {rust_key!r} at {node_id} has no reviewed legacy option")
                if not isinstance(value, str):
                    raise LegacyImportError(f"config {rust_key!r} at {node_id} must be a string")
                attrs.append(f"{option}={json.dumps(value)}")
        elif mapping["options"]:
            raise LegacyImportError(f"flowunit {unit!r} requires reviewed configuration at {node_id}")
        node_lines.append(f"  {node_id}[{', '.join(attrs)}]")
        declared[node_id] = (mapping["rust_name"], mapping)

    edge_lines = []
    for edge in edges:
        if not isinstance(edge, dict):
            raise LegacyImportError("edge must be an object")
        try:
            from_id, from_port = edge["from"].rsplit(".", 1)
            to_id, to_port = edge["to"].rsplit(".", 1)
        except (KeyError, AttributeError, ValueError) as error:
            raise LegacyImportError("edge endpoints must be node.port strings") from error
        if from_id not in declared or to_id not in declared:
            raise LegacyImportError(f"edge references undeclared node: {from_id} -> {to_id}")
        source_unit, source_mapping = declared[from_id]
        target_unit, target_mapping = declared[to_id]
        source_ports = {"out"} if source_unit == "core.input" else set(source_mapping["outputs"].values())
        target_ports = {"in"} if target_unit == "core.output" else set(target_mapping["inputs"].values())
        if from_port not in source_ports or to_port not in target_ports:
            raise LegacyImportError(f"edge ports {from_id}:{from_port} -> {to_id}:{to_port} are not reviewed")
        edge_lines.append(f"  {from_id}:{from_port} -> {to_id}:{to_port}")

    if not node_lines or not edge_lines:
        raise LegacyImportError("legacy export needs declared nodes and explicit edges")
    dot = "\n".join([f"digraph {name} {{", "  node [shape=Mrecord]"] + node_lines + [""] + edge_lines) + "\n}"
    if "'''" in dot:
        raise LegacyImportError("graph text cannot be represented inside a TOML multi-line string")
    return (
        "[driver]\ndir = \"\"\n\n[graph]\nformat = \"graphviz\"\n"
        f"queue_capacity = {capacity}\n"
        "graphconf = '''" + dot + "'''\n"
    )


def _graph_differences(expected, actual):
    differences = []
    for field in ("name", "queue_capacity"):
        if expected.get(field) != actual.get(field):
            differences.append({"field": field, "expected": expected.get(field), "actual": actual.get(field)})
    for field in ("nodes", "edges"):
        if expected.get(field) != actual.get(field):
            differences.append({
                "field": field,
                "expected_count": len(expected.get(field) or []),
                "actual_count": len(actual.get(field) or []),
            })
    return differences


def round_trip_graph(graph):
    """Export a native GraphSpec to legacy TOML, re-import, and compare losslessly."""
    exported = export_legacy(graph)
    reimported, report = convert_legacy(exported, "roundtrip.toml")
    differences = _graph_differences(graph, reimported)
    return reimported, {
        **report,
        "round_trip_scope": "native-graphspec-to-legacy-and-back",
        "lossless": not differences,
        "differences": differences,
        "exported_legacy_bytes": len(exported.encode("utf-8")),
        "notes": report["notes"] + [
            "Lossless compares name, queue_capacity, node units/configs and edge endpoints.",
            "It does not claim legacy ModelBox semantic equivalence.",
        ],
    }


def round_trip(text, filename):
    graph, _ = convert_legacy(text, filename)
    return round_trip_graph(graph)


def _main(argv):
    import argparse
    import sys

    parser = argparse.ArgumentParser(
        description="Read-only legacy ModelBox graph migration: normalize or round-trip."
    )
    parser.add_argument("path", help="legacy .toml/.conf/.dot file")
    parser.add_argument("--normalize", action="store_true", help="emit normalized intermediate representation")
    parser.add_argument("--round-trip", action="store_true", help="export the mapped subset and re-import it")
    parser.add_argument("--json", action="store_true", help="machine-readable output")
    args = parser.parse_args(argv)
    path = pathlib.Path(args.path)
    text = path.read_text(encoding="utf-8")
    try:
        if args.round_trip:
            _, report = round_trip(text, path.name)
            status = 0 if report["lossless"] else 2
        else:
            _, report = normalize_legacy(text, path.name)
            status = 0 if report["candidate_convertible"] else 2
    except LegacyImportError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(f"migration_status={report.get('migration_status') or ('lossless' if report['lossless'] else 'lossy')}")
        print(f"nodes={report['node_count']} edges={report['edge_count']}")
        if "lossless" in report:
            print(f"lossless={report['lossless']}")
            for difference in report["differences"]:
                print(f"  difference: {difference}")
        else:
            for blocker in report["blockers"]:
                print(f"  blocker: {blocker['code']} at {blocker['node_id']}: {blocker['detail']}")
    return status


if __name__ == "__main__":
    import sys

    sys.exit(_main(sys.argv[1:]))
