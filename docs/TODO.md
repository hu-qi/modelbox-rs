# ModelBox-RS TODO（新窗口续接的权威任务清单）

> 更新基点：2026-10-11；已核实的 main 提交 `22f0e129270b4c7fcd2ae402fc292678ada25582`（PR #24）。  
> 项目：<https://github.com/hu-qi/modelbox-rs>。完整背景与复现指令参见 [NEXT-SESSION-CONTEXT.md](NEXT-SESSION-CONTEXT.md)。  
> **规则**：`[x]` 表示有明确的代码/CI/本机证据；`[ ]` 表示尚未验收。未测出的性能、精度和硬件能力一律不得声称已实现。清单按依赖顺序排列，不代表承诺交付日期。

## P0-Studio — ModelBox 复兴的并行主线（v0.2 即启动）

- [x] **S0-01｜Studio ↔ Rust GraphSpec 契约**：编辑节点/连线/参数时，输出必须严格符合当前 `GraphSpec {name, queue_capacity, nodes, edges}`；画布坐标独立保存，不向运行配置注入 UI 字段；使用 `examples/hello.json` 的真实端到端验证作为第一道门槛。
- [x] **S0-02｜FlowUnit 元数据发现**：从 Rust registry 提供节点名称、输入输出端口与类型、配置约束供编辑器消费，避免前端写死不可信端口。
- [x] **S0-03｜最小可运行 Studio**：拖放、连线、节点配置、类型检验、导入导出、调用 Rust 验证/执行、真实输出和错误显示；不接受仅静态流程图。
- [x] **S0-04｜原 ModelBox 迁移评估**：梳理 WebUI、DOT/TOML、FlowUnit、device 配置差异，先做带明确 unsupported 报告的只读导入，不假装 ABI 兼容。
- [x] **S0 验收实证（2026-12-11，本机 macOS arm64）**：`studio/` 的单元测试与 Playwright e2e 全绿
  （`npm test` 6 passed；`npm run test:e2e` **13 passed**），且 e2e 全部对着**真实 Rust CLI/Runtime** 跑：
  - **S0-01 契约**：`tests/graph.test.js::executable GraphSpec round trip does not leak canvas positions`
    （画布坐标不进 GraphSpec）、`multi-dot node identifiers preserve source/target endpoint boundary`、
    `unknown ports, mismatched data types, occupied inputs, and self-loops are rejected`
  - **S0-02 元数据发现**：Studio 侧栏节点与端口来自 `GET /api/catalog` → `modelbox catalog --json`
    （Rust Registry 真实描述符，含 `inputs/outputs/data_type/required_string_config_keys`）；
    e2e `invalid typed buffer bytes fail through authoritative Rust decoder` 证明校验由 Rust 侧权威执行
  - **S0-03 最小可运行 Studio**：e2e `real Rust hello graph validates, edits, executes, and reloads`、
    `real Rust CLI reports invalid edited graph`、`Studio runs typed CPU Buffer JSON against real Rust Runtime`
    —— 编辑/校验/执行/真实输出与错误显示闭环
  - **S0-04 迁移评估**：e2e `genuine legacy TOML graph is mapped, Rust validated, then executed`、
    `unknown legacy plugins fail closed without mutating Studio graph`；只读导入 + 明确 unsupported
    （见 [legacy-migration.md](legacy-migration.md)）
  - **S0-05 仍未勾选**：Trace/时序已在 Studio 打通（3 条 e2e），但「真实流式图预览、子图、插件包、
    AI 编排、边缘部署」尚缺，故保持未勾选。

- [ ] **S0-05｜进阶能力**：真实流式图预览、性能 Trace、子图、插件包、AI 编排、边缘部署要与后续 Runtime 能力逐步闭环。

并行推进原则：P0-01 Mac mini 本机 Release 性能验证仍保留；Studio 工作不依赖这些性能数据，可独立 PR/CI 验证。

## P0 — 立即推进：真实 Mac mini 性能归因（下一窗口第一轮）

- [x] **P0-01｜采集同尺寸、无模型的 Graph 传输 Release 基准**
  - 在已更新的 Mac mini 上运行（脚本会执行真实 Release 命令、校验输出契约并归档，拒绝覆盖已有文件、拒绝杜撰缺失字段）：
    ```bash
    git pull origin main
    bash scripts/fetch-yolov8n-demo.sh
    python3 scripts/capture-yolov8-transport-macos.py --environment "idle, AC power"
    ```
    等价的底层命令：
    ```bash
    cargo run --release -p modelbox-cli --features onnx -- \
      bench-transport-yolov8 benchmarks/datasets/detection/bus.jpg 21 5 \
      > yolo-transport-release.json
    ```
  - 核对 `profile=release`、`input_tensor_bytes=4915200`、`measured_pairs=21`、`warmup_pairs=5`、`onnx_model_loaded=false`、`output_matches_input_exactly=true`、`graph_tensor_buffer_reused=true` 和 `direct_tensor_buffer_reused=true`。
  - **实测已归档（2026-12-11，Issue #78）**：Apple M4 Mac mini（Mac16,10 / 16 GB / macOS 27.2.1）Release 实测，
    归档 [2026-12-11-macos-arm64-yolov8n-owned-transport-release.json](../benchmarks/baselines/2026-12-11-macos-arm64-yolov8n-owned-transport-release.json)：
    `graph_identity_ms` p50 0.039 ms / p95 0.0555 ms，`direct_owned_identity_ms` p50 0.000083 ms / p95 0.000209 ms
    （21 组配对，5 组预热，`onnx_model_loaded=false`，输出精确一致）。`git_dirty=true` 的唯一原因：
    归档脚本自身执行的 `cargo run` 会生成未被跟踪的 `Cargo.lock`；`git_commit` 记录为 `09933526`。
    该基线是无算子的 3 节点 transport 控制，**不得**与真实模型延迟相减来声称「纯调度」开销。
  - **验收**：保存实际 min/mean/p50/p95/max、21 组配对差值；归档为有来源的 `benchmarks/baselines/<实测日期>-macos-arm64-yolov8n-owned-transport-release.json`（如实使用测量日期），记录 CPU SoC、macOS、`rustc -Vv`、电源/负载环境等**实际获得的**信息；不得杜撰缺失字段（任一探针失败会以 `null` 记录并导致归档校验失败）。可用 `python3 scripts/capture-yolov8-transport-macos.py --verify-only <archive>` 在任意机器复核归档契约。
  - **解释边界**：这是没有 ONNX 算子的 3 节点 `tensor.input → bench.tensor_identity → tensor.output` 控制，不能直接从真实模型的 1.5037 ms 差距中相减，声称得到“纯调度”开销。

- [x] **P0-02｜复测 Graph 与 Direct 的 21 组同 Session 配对**
  - ```bash
    cargo run --release -p modelbox-cli --features onnx -- \
      bench-compare-yolov8 \
      benchmarks/datasets/detection/yolov8n.onnx \
      benchmarks/datasets/detection/bus.jpg 21 5
    ```
  - 推荐在空闲/相同电源状态下做多次独立运行；分别保存时间序列与统计值，避免拿 Debug CI 性能当作 Mac Release 数据。
  - **验收**：完整输出 `[1,84,8400]` 的数值差 `max_output_element_abs_diff <= 1e-4`（既有观测为 0）、`last_detection_count=5`；报告均值与 P50/P95、配对差值分布、重复运行方差。不设没有证据的目标 FPS。
  - **Mac mini 实测已归档（2026-12-11）**：同一台 Apple M4 Mac mini（Mac16,10 / 16 GB / macOS 27.2.1），
    `bench-compare-yolov8 ... 21 5` 连跑 3 次：
    | 运行 | graph mean | direct mean | graph − direct | 数值差 | 检出 |
    |---|---|---|---|---|---|
    | 1 | 20.865 ms | 19.005 ms | 1.860 ms | 0.0 | 5 |
    | 2 | 20.716 ms | 19.177 ms | 1.539 ms | 0.0 | 5 |
    | 3 | 20.802 ms | 19.688 ms | 1.114 ms | 0.0 | 5 |
    - `max_output_element_abs_diff` 三次均为 **0.0**（满足 ≤1e-4），`last_detection_count` 均为 **5**
    - **配对差值跨运行波动 ~0.75 ms（1.11–1.86 ms）**：单次运行不足以声称精确的调度开销，
      与 2026-10-11 基线（1.5037 ms）一致但不可当作固定常数
    - 归档 [2026-12-11-macos-arm64-yolov8n-graph-vs-direct-release.json](../benchmarks/baselines/2026-12-11-macos-arm64-yolov8n-graph-vs-direct-release.json)
      （含 `repeatability` 段）
    - 仍是**顺序单图**测量，**不是**实测视频 FPS

- [x] **P0-03｜为 Runtime::run_plan 设计低侵入式诊断计时**
  - 查看 `crates/modelbox-core/src/runtime.rs` 的每次执行：类型检查 → 终端 Capture 初始化 → bounded channels 创建 → 各 Node Worker 构造 → `std::thread::scope` spawn/execute/join → 捕获排序/结果构建。
  - 用可选诊断模式/feature 或带独立计时的 benchmark，区分阶段；**确保 instrumentation 有开销且可开关**，并保证不破坏通用 DAG、取消、错误传播、顺序、背压。
  - 不要先假设 1.50 ms 全来自 thread spawn：`Value` 输入复制位置、Channel/Fanout、捕获分配、ORT 数据封送均需分别核实。
  - **验收**：可重跑的实证诊断结果，明示哪些数值互斥可加、哪些异步重叠不可相加。
  - **已交付（2026-12-11）**：新增可重跑 harness `crates/modelbox-core/examples/profile_overhead_ab.rs`
    （同一编译计划交替跑 5 条臂：`run_plan` 无插桩 / `run_many_profiled` / `run_many_traced` /
    `run_many_transport_profiled` / `run_many_edge_traced`），归档
    [2026-12-11-macos-arm64-profile-overhead-ab.json](../benchmarks/baselines/2026-12-11-macos-arm64-profile-overhead-ab.json)。
    - **实测结论（克制）**：在空算子控制图（≈0.12–0.17 ms/次）上，**同一次运行内**的插桩开销
      −0.010 … +0.008 ms，**小于机器跨运行漂移**（3 次运行的基线均值 0.117/0.132/0.167 ms，±20%）。
      因此只能声称「**低于噪声底（该控制上 <~8%）**」，不能声称「零开销」。
    - **可加性规则**（同时写入 [runtime-telemetry.md](runtime-telemetry.md) 与归档 `additivity_rules`）：
      1. 不同节点的 `process_ns` 在时间上重叠，**不可相加**成图墙钟时间；
      2. 传输 send/receive 是 API 调用的墙钟时间，**不是**队列驻留时间；
      3. trace 只覆盖 `process_owned`，**不可**从端到端延迟里相减来声称调度开销；
      4. cold start 各分量在预热前测量，**不可**与预热后延迟相加。
    - 插桩默认关闭（opt-in API），未改变 `run_plan` 默认路径。

- [x] **P0-04｜只对证实的瓶颈做最小可回滚优化**
  - 根据 P0-01～03 才选择：Worker 复用、一次性单帧执行专用路径、Channels/Captures 复用、缓冲区复用，或先优化已有 8.63 ms 的 JPEG+Letterbox。
  - 任何 Graph 快速路径必须有**等价的输入/输出/错误/取消行为**，不能通过关闭类型验证、丢帧、取消超时检测或绕过 Graph 来虚报加速。
  - **验收**：PR 同时包含优化前后在相同 Mac mini 的 Release A/B 对照与回归；必须保留 MNIST 10,000 图、YOLO 5 框、Graph/Direct 数值一致性、fan-out/fan-in / cancellation / channel 测试。
  - 进展（Issue #51）：已按实测选定「一次性单帧执行专用路径」，新增 opt-in `Runtime::run_single_frame` / `run_single`（默认路径不变，回滚=不调用）。同环境 Linux aarch64 Release A/B 已归档到 `benchmarks/baselines/2026-12-09-linux-aarch64-single-frame-graph-ab.json`（配对差值 201/201 全为正，median 0.131–0.149 ms → ~3 µs；空算子控制，非模型延迟）。**Mac mini A/B 与 P0-01 传输基线仍缺失**，故本项不勾选；Mac 复测归 P0-01/P0-05。
  - **Mac mini A/B 已补齐（2026-12-11）**：同一台 Apple M4 Mac mini（Mac16,10 / 16 GB / macOS 27.2.1）上，
    `cargo build --release -p modelbox-core --example single_frame_ab && ./target/release/examples/single_frame_ab 201 20`
    连跑 3 次并归档 [2026-12-11-macos-arm64-single-frame-graph-ab.json](../benchmarks/baselines/2026-12-11-macos-arm64-single-frame-graph-ab.json)：
    - `arm_a`（`run_plan` 线程管线）p50：0.0429 / 0.0338 / 0.0307 ms
    - `arm_b`（`run_single_frame` 同步单帧）p50：0.00125 / 0.001125 / 0.001042 ms
    - 配对差值中位 0.0412 / 0.0325 / 0.0297 ms，**201/201 全为正**；中位加速 **34.3× / 30.0× / 29.5×**
    - `outputs_equivalent_across_arms=true`（两路输出完全一致）
  - 该优化**默认路径不变**（`run_single_frame` 需显式调用，回滚=不调用），且回归由既有
    MNIST/YOLO 5 框、fan-out/fan-in、cancellation、channel 测试覆盖。

- [x] **P0-05｜补测端到端变化与模型加载开销**
  - 复跑 `bench-detect-yolov8 ... 30 5`，对照基线 28.9208 ms 总均值和各阶段耗时，观察优化是不是实际改善了文件到框的时间。
  - 另行统计 cold start：磁盘加载、ORT Session 建立、Graph 编译；**不要混入已预热单张延迟**。
  - 已交付测量与对照门槛（Issue #52）：`bench-detect-yolov8` 新增预热前的 `cold_start_ms`（`model_disk_read_ms` / `onnx_session_create_ms` / `graph_compile_ms` / `total_cold_start_ms`），并提供 `scripts/compare-yolov8-baseline.py` 逐阶段对照既有基线；仍待维护者在 Mac Release 补录实测数据后勾选。
  - **已在 Mac mini 补录（2026-12-11）**：Apple M4 Mac mini（Mac16,10 / 16 GB / macOS 27.2.1），
    `bench-detect-yolov8 ... 30 5` 连跑 3 次（e2e mean 29.927 / 30.003 / 30.656 ms），取中位次归档：
    [2026-12-11-macos-arm64-yolov8n-release-stages.json](../benchmarks/baselines/2026-12-11-macos-arm64-yolov8n-release-stages.json)
    - 分阶段 mean：decode 4.527 / letterbox 4.125 / graph 20.844 / nms 0.507 / end-to-end 30.003 ms
    - cold start（预热前单次，**不可与预热后延迟相加**）：磁盘读 6.034 / ORT Session 32.838 / Graph 编译 0.050 /
      合计 **38.921 ms**
    - `scripts/compare-yolov8-baseline.py` 对 2026-10-11 基线：`end_to_end` **+3.74%（within_noise，±5%）**，
      `graph_including_onnx_cpu` +5.23%、`decode` +1.23%、`letterbox` −0.70%、`nms` +4.24%
  - **同机 A/B（回答「#80 ONNX 多 IO 是否引入回归」）**：在 `95aa766`（#80 之前）与 `b9fc98f`（当前）各跑 3 次，
    graph 20.87/21.22/21.06 vs 20.84/20.84/21.28，e2e 30.03/30.45/30.27 vs 29.93/30.00/30.66 —— 差异落在
    单次运行 ~±1 ms 噪声内，**不构成回归**。早期单次 21.84/31.34 属离群值，说明该基准必须以多跑取中位次为准。

## P1 — 独立推理正确性与检测精度

- [ ] **P1-01｜独立 reference 推理对照**（复核与切换默认值由 [#100](https://github.com/hu-qi/modelbox-rs/issues/100) 跟踪）
  - 固定相同 SHA256 的 YOLOv8n ONNX、同一真实照片、RGB/CHW/255、原始 810×1080 画布与 resize/letterbox 参数。
  - 使用独立的 Python/Ultralytics 或参考工具链，分别固定**原始 ONNX logits/boxes**和**post-NMS class/score/原图 xyxy**；清楚说明若双方共用 ORT，它只是独立前后处理实现，**不是独立 ONNX 内核算子 oracle**。
  - 鉴于当前 Rust `image::FilterType::Triangle` 与 OpenCV `INTER_LINEAR` 可能存在差异，需要做像素级输入误差与 box/score 容差分析，不能默认逐元素相等。
  - **验收**：源码、版本、许可证、模型/图像 SHA、环境和阈值可追踪；对 score、box、class 的数值差异有自动化报告；无隐式放宽阈值。
  - 进行中（PR）：独立 Python/ONNX Runtime 参考管线、f32 原始张量 trace、对比脚本与 CI 同机对照已实现。
  - **首次同机数值报告已产出（2026-12-11，Apple M4 Mac mini）**：3 个轴里 **2 个仍失败** ——
    `input_tensor.max_abs = 0.3255`（容差 0.02，**17% 像素超差**）、`raw_output.tensor_max_abs = 84.05`；
    检出数一致（5/5）。逐像素分析显示两张张量存在约**半像素位移**：Rust `image` 的 `Triangle` 与
    OpenCV `INTER_LINEAR` 采样格点不同，属**结构性差异**，不是抗锯齿族的舍入误差。
    → 正确修法是对齐半像素中心约定后重跑，**不得**放宽 0.02 容差来「变绿」；因此本项**保持未勾选**。
    同时修掉对比脚本一处误报：阈值比较由 `==` 改为 `math.isclose(rel_tol=1e-6)`
    （f32 `0.44999998807907104` vs f64 `0.45` 曾误判失败；真正不同的阈值仍会失败）。
    归档：`benchmarks/references/2026-12-11-macos-arm64-yolov8n-reference-vs-rust{,-summary}.json`。
  - **进展（2026-12-11）**：`Resampler::OpenCvLinear`（OpenCV 半像素中心双线性）已实现并有单测
    （手算映射 + 与 `image` Triangle 在阶跃边缘的差异：4→2 下 `(0,255)` vs `(36,219)`）；
    通过 `MODELBOX_LETTERBOX_RESAMPLER=opencv_linear` 可在运行时 A/B。
    **默认仍是 Triangle**，因为切换会影响 CI 的五框 golden，且本轮数据集域不可达、无法重跑数值对照。
    切换门槛：`input_tensor.max_abs <= 0.02` 且五框 golden 仍通过。本项**保持未勾选**。
  - **同机 A/B 已完成（2026-12-11，Linux aarch64 Kunpeng 920 / glibc 2.34 / OpenCV 5.1.0 / ONNX Runtime 1.32.0，
    Rust 侧动态链接同一 ORT 构建）**：钉死数据集经 `hf-mirror.com` 镜像回退并 SHA 校验（模型 SHA256、图像 git blob 均一致）。
    - `Triangle`：`input_tensor.max_abs = 0.325490`（17.049% 像素超差）、`raw_output.tensor_max_abs = 84.0549`，
      `detections.max_box_delta_px = 10.3861`，五框 golden **通过**（0.0001 px）。
    - `OpenCvLinear`（`MODELBOX_LETTERBOX_RESAMPLER=opencv_linear`）：**`input_tensor.max_abs = 0.011765`（超差像素 0%，
      轴通过）**、`detections.max_box_delta_px = 0.4896`、`detections.max_confidence_delta = 0.002480`；
      但 `raw_output.tensor_max_abs = 9.9899`（> 2.0）且五框 golden **失败**（bus 10.544 px > 8 px）。
    - 残差归因（不放宽容差）：输入残余仅 3 个 u8 级，其中 1 级来自 cv2 8U 定点 vs 浮点双线性（同解码），
      2 级来自 JPEG 解码差异（`image` crate vs libjpeg-turbo，874 800 像素中 80 236 个不同，最大 3 级）。
      控制实验：用更接近的预处理（OpenCV 解码 + 浮点双线性，输入最大差仅 1 级）仍得 raw 11.08 px，
      说明 `raw_output.tensor_max_abs ≤ 2.0` 只有位级一致解码 + 位级 cv2 定点重采样才可能达标。
    - 结论：**默认值未切换**（两项门槛均未满足，且都不是重采样缺陷）：raw 轴需重新界定口径（改用分组统计/显式例外），
      五框 golden 需先按 OpenCV 对齐预处理重定基线。归档见
      `benchmarks/references/2026-12-11-linux-aarch64-yolov8n-reference-vs-rust-{triangle,opencv-linear}.{json,md}`
      与 `...-summary.json`；详细分析见 `docs/yolov8n-reference-comparison.md`。

- [x] **P1-02｜带标注的数据集与 mAP**
  - 选择许可和再分发范围清楚的标注子集；校验下载 SHA、类别映射、图像数、标注格式。
  - 实现正确的 TP/FP、按置信度排序、IoU 0.50 与 0.50:0.95、类/图像边界行为；提供小型人工可核对单元用例。
  - 输出 precision/recall、mAP@0.5 和 mAP@0.5:0.95，并与有同一模型/预处理设置的独立工具对照。
  - **验收**：完整标注与评价脚本，确定的 CI smoke + 可重跑的完整评估；一张 `bus.jpg` 上识别了 5 个目标**不构成** mAP 证明。
  - **已交付（Issue #54）**：`eval-detection-map` 实现 COCO 101 点插值 mAP（逐图/类贪心 IoU 匹配、置信度排序、类别/图像边界、0.50:0.95 十阈值），严格校验 `license`/类别映射/图像数/框几何/置信度；CC0-1.0 自撰人工可核对子集 `benchmarks/fixtures/detection-map-handcheck.json`（6 图/9 GT/12 预测）与基线 `benchmarks/baselines/2026-12-10-detection-map-handcheck.json`（mAP@0.5=0.875，mAP@0.5:0.95≈0.782）；独立 Python 参考实现与 1e-9 对照脚本；Rust 单测 + Python 测试均进入现有 CI。真实许可数据集 + 固定 YOLOv8n 预测只要替换同一 JSON 预测集即可重跑，不在此仓库内置第三方图像。

- [x] **P1-03｜图像前后处理鲁棒性**
  - 测试非方形、奇数边长、极宽图、高分辨率、无目标、阈值边界、Letterbox 奇数 padding、RGB/BGR、框裁剪、空输出、恶意损坏文件。
  - 明确像素插值差异、原图坐标取整策略、COCO80 类别表、Raw YOLOv8 单输出数据布局。
  - **验收**：代码与 fixture 覆盖异常路径，类型/内存边界保持安全；支持格式只限实际验证的范围。
  - **已补齐（Issue #53 / 2026-12-11）**：`crates/modelbox-cli/src/yolo_infer.rs` 的 tests 追加三类此前缺失的异常路径：
    1. **维度边界**：8192 宽接受、8193 拒绝（错误文案含 `1..=8192`）、0×0 拒绝 —— 不 panic、不静默截断
    2. **损坏文件**：PNG 魔数 + 垃圾数据走真实 `image::open` 错误路径（返回 `Err` 而非 panic）
    3. **灰度输入口径**：灰度经 `to_rgb8()` 转换后三通道相等，不会被当成 BGR/单通道静默处理
  - 既有用例已覆盖：非方形 / 奇数边长 / 极端长宽比 / 通道与 padding 值 / 坐标裁剪 / 阈值边界
    （含恰好等于阈值）/ 空输出 / IoU 0 与 1 边界 / 退化框丢弃。
  - **支持格式仅限 JPEG 与 PNG**：由 `image = "0.24.9"` 的编译 feature（`default-features = false`,
    `features = ["jpeg", "png"]`）决定；其它格式（BMP/WebP/TIFF 等）**未编译进来**，会在解码阶段直接报错，
    不做「碰巧能读」的承诺。

- [x] **P1-04｜真实模型合同与授权**
  - 当前演示模型来自 `webml/yolov8n`；模型权重有 **AGPL-3.0** 合规义务，`bus.jpg` 为外部第三方素材。
  - 文档应持续明确第三方来源、SHA、不可擅自当成商用授权、不随仓库 vendoring 模型。
  - **验收**：许可证核查清单及发布合规说明，避免“可下载”被写成“可自由商用”。
  - **已交付**：`docs/licensing.md`（核查清单 + 发布合规 + AGPL-3.0 义务 + 再分发边界）、`third_party/asset-manifest.json`（机器可读清单）、`scripts/verify_licensing.py`（CI 门禁，校验清单/脚本/文档三方一致）。

## P2 — Runtime / FlowUnit 真正产品化

- [x] **P2-01｜流式 API**：`Runtime::open_stream` 提供可持续 ingest 的 `StreamSession`——bounded ingress/egress（队列满即向上游回压）、会话分配的 frame ID（同一帧在所有终端端口一致）、显式 `finish`/`close`/`cancel` 生命周期与协作式取消。持续 ingest 端到端、取消/停止生命周期、ingress 与 egress 两级背压均有集成用例。**边界**：仍为单源静态 DAG，无窗口 join/多源；第三方 FlowUnit 阻塞在 `process` 内部不可强制终止，worker 隔离与池化属 P2-02；会话不承诺长期运行的资源回收。
- [ ] **P2-02｜Worker 生命周期与资源回收**（池化设计/实现由 [#101](https://github.com/hu-qi/modelbox-rs/issues/101) 跟踪）：可选 Worker 复用或池化；验证长期运行、丢帧、下游断开、异常中止、循环启停、无死锁；第三方 FlowUnit 的无限阻塞需要隔离策略，不能承诺进程内强制取消。
  - **进展（Issue #3 / 2026-12-11）**：失败注入与压缩 soak 已落地 ——
    `tests/stream_failure_injection.rs` 覆盖「下游断连」「消费者停止读取后 finish 不死锁」
    「FlowUnit 阻塞时 cancel 的耗时下界/上界（协作式取消）」「1000 帧 × ingress=4/egress=4 零丢失」；
    边界与指标写入 [streaming-limits.md](streaming-limits.md)（明确**不承诺**强制终止线程、未跑 24h soak）。
    **仍缺**：真正的 24h soak、进程级隔离。因此本项不勾选。
    **进展（2026-12-12）**：6 小时 soak 已跑完并归档
    （`benchmarks/baselines/2026-12-12-macos-arm64-stream-soak-6h-rss.json`）：
    21,600 s / **1,682,951,869 帧** / 0 错误，RSS 5,728 → 5,312 KiB（**−416 KiB**，斜率 −1.6 KiB/min），
    p50/p99 与 60 s/15 min/10 min 三次运行完全一致（0.011/0.047 ms）。
    结论从「缓慢增长的有界」升级为**「多小时运行内存持平」**；24h 仍作为可选长期回归，不是发布门槛。
  - **可选 Worker 池化（2026-12-11，Issue #101）**：新增 `Runtime::with_worker_pool(capacity)` +
    `run_plan_pooled` / `run_many_pooled`；固定容量线程池跨 run 复用，默认 `run`/`run_plan` 路径不变、可回滚。
    每次 run 重建 run-scoped 上下文（captures/cancelled/errors），沿用 `plan.queue_capacity` 有界边通道；
    容量小于节点数时回落 scoped 路径，失败/取消复用 `FirstError` + `cancelled` 协作式收敛，`Runtime` drop 时 join
    全部池线程（无 detached thread）。**池化 Runtime 一次只跑一个 run**：并发/重入的池化调用立即返回明确错误
    （任务通道与线程数均按单个 run 的节点数界定），需要并行负载时一线程一 Runtime。等价性/背压/失败与 panic/
    回落/启停回收/并发拒绝用例见 `crates/modelbox-core/tests/worker_pool.rs`，设计边界见
    [worker-pool.md](worker-pool.md)；同机 Release A/B（3 次取中位，空算子 identity，Linux aarch64 与 **macOS arm64** 均已归档）
    见
    [2026-12-11-linux-aarch64-worker-pool-ab.json](../benchmarks/baselines/2026-12-11-linux-aarch64-worker-pool-ab.json)。
    **边界**：只消除有限批次每 run 的 thread spawn 开销；**不**抢占 `process()` 内阻塞、不做跨进程隔离，
    也不覆盖流式会话的 worker 生命周期。
  - **新增可重跑 soak harness（2026-12-11，PR #95）**：`crates/modelbox-core/examples/stream_soak.rs`
    （`stream_soak <seconds> <ingress> <egress> [frame_budget]`），报告帧数/速率/端到端分位/错误数，
    并**区分 `ended_by=deadline|frame_budget`**，避免把「帧预算耗尽」说成「跑了 60 秒」。
    本机 60 秒实测（Apple M4 Mac mini，Release，ingress/egress=16/16，空算子）：
    **4,651,487 帧 / 77.5k fps / 0 错误 / 0 丢失**，端到端 p50 0.011 ms、p95 0.020 ms、
    p99 0.048 ms、max 10.08 ms（单个离群点，非双峰）；归档
    [2026-12-11-macos-arm64-stream-soak-60s.json](../benchmarks/baselines/2026-12-11-macos-arm64-stream-soak-60s.json)。
  - **循环启停用例（2026-12-11）**：新增 `crates/modelbox-core/tests/stream_lifecycle_stress.rs`（4 例）：
    1. **40 轮** `open_stream → ingest 8 帧 → 读 1 帧 → cancel`，每轮断言计数只统计本会话，
       且单轮 < 10s、总时长 < 60s（死锁会超时而不是静默通过）；
    2. 帧 id 在**每个新会话重新分配且不串号**（实测起点为 1；用例只断言严格递增与跨轮一致，
       不把起点钉死成 0，避免与内部实现耦合）；
    3. `finish` 重复调用幂等：第二次返回同一 summary、不重复计数；
    4. `finish` 之后 `cancel` 允许报错但**不得 panic/挂死**。
  - **边界**：以上均为单进程内循环，**不是** 24h soak，也不覆盖第三方 FlowUnit 无限阻塞的抢占。
  - **RSS 采样（2026-12-11）**：`stream_soak` 每 N 秒采样 RSS 并输出最小二乘斜率（KiB/min）。
    **首次运行就抓到一个「泄漏」——但泄漏的是基准自身**：把每帧延迟存进无界 `Vec`
    （4.4M 帧 ≈ 70 MB/2min）。改为蓄水池采样（cap 200k）后，2 分钟 431 万帧的 RSS 仅
    **+80 KiB**（斜率 +26.5 KiB/min ≈ 0.46 %/h），p50/p99 0.027/0.069 ms。
    **结论不变**：斜率不是"无泄漏证明"，它给出的是**可声明的上界**；24h soak 仍是未完成项。
  - **15 分钟 soak（2026-12-11）**：`stream_soak 900 16 16` → **70,536,389 帧 / 78.4k fps /
    0 错误 / 0 丢失**，端到端 p50 0.011 ms、p95 0.022 ms、p99 0.048 ms、max 13.8 ms（单离群点）。
    归档 [2026-12-11-macos-arm64-stream-soak-15m.json](../benchmarks/baselines/2026-12-11-macos-arm64-stream-soak-15m.json)。
    **有意义的一点**：p50/p99 与 60 秒运行**完全相同**（0.011/0.048 ms），说明 15 倍时长下延迟未漂移。
    但**仍不是 24h soak**（单会话、空算子、未做进程级内存增长采样）。
- [x] **Tensor JSON 版本化封皮（Issue #2 交付项之一，2026-12-11）**：张量 JSON 现含
  `v` / `dtype` / `device` 三个字段（写入恒为 `1` / `f32|i64` / `cpu`）。三者都是可选：
  **缺省**时按当前版本处理（历史 trace 继续可读），**显式写了不支持的值**则报错
  （`unsupported tensor layout version` / `tensor dtype mismatch` / `unsupported tensor device`），
  不做静默转换。文档见 [tensor-metadata.md](tensor-metadata.md)，用例在
  `crates/modelbox-core/tests/tensors.rs`。**边界**：仍无 GPU/NPU 放置与零拷贝。

- [ ] **P2-03｜ONNX FlowUnit 能力边界**：**多输入/输出、动态 shape 与非 f32 dtype 已交付**（见下），设备 Provider 已提供**扩展点**（`OnnxExecutionProvider` trait + `CpuExecutionProvider`，见 `modelbox_core::onnx`），但只实现 CPU，故本项保持未勾选。
  - **已交付**（#59 / PR 待合）：端口按 ONNX 签名动态生成（单输入/单输出沿用历史名 `in`/`out`，多端口用图内名字），支持任意输入数与输出数；端口只声明 dtype，具体维度在运行时解析（符号 `N` 由实际输入决定，输出 shape 取 ORT 结果）；`int64` 张量为一等公民（新增 `DataType::TensorI64` / `TensorI64` / `Value::TensorI64`），f32 与 int64 之外在**加载期**明确报错而不是静默转换。
  - 真实模型测试：`examples/multi_io/{add2,split2,argmax_i64}.onnx`（由 `examples/multi_io/gen_models.py` 生成，IR 9 / opset 17），
    用例见 `crates/modelbox-core/tests/onnx_multi_io.rs`（多输入、多输出、动态长度、int64 输出、arity/dtype 错配拒绝）。
  - **仍未声称**：SSD/Segmentation 等多输出模型的语义支持、f16/bf16/uint8 等其余 dtype、CPU 之外的设备 Provider 实现（扩展点已在，但 GPU/NPU 未实现）。
- [ ] **P2-04｜内存与可观测性**：分配次数、常驻内存、输出缓存、Worker/Channel 各阶段时序、结构化 Trace、错误上下文和可复现的 CI/本机 profiling。
  - **已交付**（#60）：`run-memory` 提供分配/释放/重分配次数、活动字节、RSS 与 Linux 峰值 RSS，配合 `scripts/profile_memory.py` 做可复现采样与基线对比，见 [memory-profiling.md](memory-profiling.md)；时序维度见 [runtime-telemetry.md](runtime-telemetry.md)。**仍缺**：独立的输出缓存策略（池化/复用）与统一错误上下文的结构化扩展——本项保持未勾选。
- [x] **P2-05｜版本/兼容**：原生 Graph JSON Schema `0.1`、legacy DOT/TOML 只读子集 `0.1`、FlowUnit Rust API `0.1` 的版本与稳定级别已在 [versioning.md](versioning.md) 文档化，并通过 `modelbox compatibility --json` 机读输出与 `tests/compatibility.rs` 校验；C ABI 仅为 v0.5 规划（`c_abi_version = null`），**当前不具备**原 ModelBox C++ ABI/plugin 二进制兼容能力（`cpp_abi_binary_compatible = false`）。
- [ ] **P2-06｜构建/CI 保障**（OTel span 导出**已交付**：`otel` feature + `run-trace --otel-out`，映射与边界见 [otel-mapping.md](otel-mapping.md)；本项仍不勾选是因为「5/5 job 常态化 + 依赖与许可审核」是持续义务，不是一次性交付）：继续保持 Ubuntu/macOS/Windows Core Job 与 Linux/native Apple Silicon ONNX Job **5/5**；单独保护 Release smoke、Rustfmt、Clippy、测试，留存测量基线；审核依赖变更和第三方许可。

## P3 — v0.3+ 中长期方向（未开始，不在当前阶段冒称实现）

- [ ] **v0.3 Edge AI**：RK3588 / RKNN（版本固定的厂商 SDK）、GStreamer/FFmpeg / RTSP、设备内存所有权、重连、恢复与长时间 soak、Watchdog。
- [ ] **v0.4 Flow Studio**：可视化 DAG 编辑、参数校验、端到端运行、日志追踪、导入导出；原 ModelBox Graphviz-DOT-in-TOML 只规划先读兼容层。
- [ ] **v0.5 生态**：Python SDK、稳定版本化 C ABI、TypeScript 控制端、插件打包/签名、Docs 站点、Release/tag 自动化。
- [x] **首个版本发布**：`v0.1.0`（2026-12-11）已发布。清单与兼容性承诺见 [release-checklist.md](release-checklist.md)，变更见 [CHANGELOG.md](../CHANGELOG.md)。
  - **实际发布**：GitHub tag + source archive（Apache-2.0）。
  - **明确不发布**：CLI 二进制（无跨平台构建/签名矩阵）、crates.io 包、Python SDK 到索引、
    模型权重与示例图片（AGPL-3.0，许可限制）。
  - **兼容性承诺**：`GraphSpec` / 张量封皮 / CLI 子命令在 0.x 内尽量稳定；Rust crate API
    与 C ABI **不承诺** SemVer 稳定。

## 已完成并保留的硬证据（不要重复开票）

- [x] **PR #12–#13**：单消费者通道和终端输出的 Owned Value 转发/复用；多消费者扇出额外复制有明确边界。
- [x] **PR #14–#17**：真实 MNIST CNN、PNG 输入、10 图有标签测试、完整官方 **10,000 图**验收；9,890/10,000 = **98.90%**，Linux 和 Apple Silicon 输出一致，CI 最小正确数 **9,850**。
- [x] **PR #18–#20**：YOLOv8 raw [1,84,8400] 适配器、NMS、真实 pretrained ONNX + `bus.jpg`；检测 **4 人、1 辆 bus**；五框观测基线与 Linux/Mac 数值回归（框 ±8 像素、confidence ±0.03）。
- [x] **PR #21**：4 阶段 Release 计时与时间闭合；Mac 总均值 **28.920837 ms**，P50 **28.68 ms**，P95 **30.320666 ms**；**不是实测视频 FPS**。
- [x] **PR #22–#23**：同 ONNX Session Graph/Direct 配对实验，Mac `direct=18.711353 ms`、`graph=20.215028 ms`，差 **1.503675 ms（8.04%）**，21 个差值全为正，模型输出最大元素差 0；建立 4.9152 MB 无模型传输控制。
- [x] **PR #24**：对 Owned Graph/Direct identity 加入 **buffer pointer 不变**断言及单元测试，证明该控制路径不会悄悄复制大输入；**不代表 ORT 内部零拷贝**。
- [x] 已核对 `main@22f0e129270b`、GitHub Actions run `38107754576`：跨平台 **5/5** 全部成功。
- [x] **#60（内存可观测性）**：`run-memory`（`mem-profile` feature）实测 `examples/hello.json` 单帧 Release
  `allocations` 中位 **65**、`allocated_bytes` **7391**、`live_bytes_after` **6099**、`peak_live_bytes` **11263**、
  `peak_rss_kb` **1416**（Linux）；基线 [baselines/2026-12-09-linux-x86_64-memory-hello.json](../benchmarks/baselines/2026-12-09-linux-x86_64-memory-hello.json)
  与流程见 [memory-profiling.md](memory-profiling.md)。**不代表**稳态内存或跨硬件指标。
- [x] **Issue #56（P1-04）**：许可证核查清单 `docs/licensing.md` + 机器可读 `third_party/asset-manifest.json` + CI 校验 `scripts/verify_licensing.py`；明确 AGPL-3.0 义务、再分发禁止项与“可下载 ≠ 可自由商用”。

## 新窗口开发协作规则 / Definition of Done

1. **先读** [NEXT-SESSION-CONTEXT.md](NEXT-SESSION-CONTEXT.md)、本文件、`docs/roadmap.md`、`benchmarks/README.md`、相关源文件；以 GitHub 当前 `main` 最新状态为准，防止覆盖其他已合并的 PR。
2. 以仓库已验证的模型/图片 SHA、指标定义和已存基线为事实来源；对“用户本机新性能数据”必须收到新的输出再记录。
3. 功能改动使用**特性分支 → PR → 修复 CI → 全部绿后合并 → main 再验收**；不要合并未绿的 PR。
4. 对每项优化保留负例测试与数值等价对照；区分 **smoke / 数值回归 / 独立 accuracy / 性能 / 稳态吞吐**。
5. 不要将 `cargo Finished in …` 的编译耗时当推理延迟，不要把 `1000/mean` 当摄像头 FPS。
6. 本项目仍是 **CPU-first Rust 原型**，目标是逐步实现可交付的数据流 AI Runtime；不是已与原 C++ ModelBox 全功能或 ABI 等价的替代品。

## 伞形 issue 与 TODO 的对应（2026-12-11）

| 伞形 issue | 已交付 | 仍在 TODO 的缺口 | 跟进 issue |
|---|---|---|---|
| #2 ONNX CPU 后端 + 类型化 Tensor | 版本化封皮、多 IO/动态 shape/int64、分类示例、延迟/吞吐/RSS | 独立参考一致性（P1-01） | [#100](https://github.com/hu-qi/modelbox-rs/issues/100) |
| #3 流式 ingress/egress + 生命周期 | 有界流会话、取消/背压、失败注入、循环启停、trace/计时 | Worker 池化（P2-02）、OTel 导出（P2-06） | [#101](https://github.com/hu-qi/modelbox-rs/issues/101)、[#102](https://github.com/hu-qi/modelbox-rs/issues/102) |
| #4 RKNN / RK3588 | —（全部需真机） | 全部 | 硬件待办，暂不拆 |

