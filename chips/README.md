# AppSDK Sealed WASM Chips（`v0.1.0023`）

本目录承载吸收进 AppSDK 的通用高价值 Chip 源码、标准 WASM 封测门禁以及不可变 `.wasm` 封测产物。

## 两阶段推进模型

1. 第一阶段（业务侧芯片化与局部收口）：在消费方仓库按 [Chip 算子规格](../sdk-skill-sources/appsdk-project-governance/references/chip-spec.md) 完成冷输入表分离、零拷贝端口改造与去特化验证。
2. 第二阶段（切换至 AppSDK 标准发布版本）：AppSDK 吸收通用芯片并完成全套 `appsdk-chip-wasm/v1` 标准封测与不可变封版（`v0.1.0021`）。各消费分支只需把本地平行芯片实现替换为加载本标准发布版本的只读 `.wasm` 产物并删除旧实现，即可合并收口为同一版。

## 本版已封测发布的标准芯片目录（`chips/sealed/index.json`）

| Chip ID | 版本 | 泛化类别 | 冷输入表（`table_ptr`） | 热输入（`input_ptr`）与输出 |
|---|---|---|---|---|
| `rule-gate-chip` | `0.1.0` | `table-dispatch-gate` | 换行分隔 `key=value` 静态路由/权限表 | 键字符串 → 精确映射值（零堆分配） |
| `inference-budget-chip` | `0.1.0` | `inference-context-budget` | 窗口阈值、保留配额、轮换周期、开销与拒绝策略 | `BudgetEvalInput`（含 32B O(delta) `TokenCursor`）→ `BudgetStepPlan` |
| `inference-wire-encode-chip` | `0.1.0` | `llm-wire-protocol-encode` | 协议、默认 URL、静态头、切分标记、Thinking/Reasoning 模型与档位表（不可变旧版） | `WireEncodeRequest` → 零 DOM 直写 `EncodedWireEnvelope` |
| `inference-wire-encode-chip` | `0.2.0` | `llm-wire-protocol-encode` | 协议（新增 `openai-chat` `/v1/chat/completions`）、默认 URL、静态头、切分标记、Thinking/Reasoning 模型与档位表 | `WireEncodeRequest` → 零 DOM 直写 `EncodedWireEnvelope`（支持 `responses` / `codex-responses` / `anthropic` / `openai-chat`） |
| `inference-sse-decode-chip` | `0.1.0` | `llm-sse-stream-decode` | 协议、瞬态错误类型、工具名双下划线回退开关、TPS 估计参数（不可变旧版） | `SseDecodeRequest`（SSE 数据帧）→ `DecodedStepOutput` |
| `inference-sse-decode-chip` | `0.2.0` | `llm-sse-stream-decode` | 协议、瞬态错误类型、`unknown_error_retryable`、`error_mode`（`structured`/`refuse_code`）、`preserve_chunk_boundaries`、`sse_tail_window`（不可变旧版） | `SseDecodeRequest`（`sse_data_lines` 或直传 `json_response`，可选 `preserve_chunk_boundaries`）→ `DecodeOutcome`（`status: "ok"` 含可选 `textChunks`/`reasoningChunks`；`status: "error"` 含 `errorCode`/`retryable`/`message`/`sseTail`/`upstreamKind`） |
| `inference-sse-decode-chip` | `0.3.0` | `llm-sse-stream-decode` | 同 `0.2.0`，协议新增 `openai-chat`（`/v1/chat/completions` SSE 与非流式 JSON、`finish_reason` 状态表、trailing `usage` 与 `cached_tokens` 归一化） | `SseDecodeRequest` → `DecodeOutcome`（支持 `responses` / `codex-responses` / `anthropic` / `openai-chat`） |
| `inference-hygiene-chip` | `0.1.0` | `agent-tool-message-hygiene` | 缺口补全模板、头尾截断比例与上限、熔断阈值与原因模板 | `HygieneRequest`（`sanitize_pairing` / `reduce_tool_batch`）→ 清理结果 |

`inference-sse-decode-chip@0.1.0`/`0.2.0` 与 `inference-wire-encode-chip@0.1.0` 保持只读不可变与现有 `index.json` 条目共存，新消费者或升级分支应直接切换至 `inference-wire-encode-chip@0.2.0` 与 `inference-sse-decode-chip@0.3.0`。

## 封测与安装命令

1. 单独验证某芯片（原生单测 + `wasm32-unknown-unknown` 编译 + 5 项标准 WASM 门禁）：

```sh
bash scripts/seal-wasm-chip.sh chips/inference-sse-decode-chip
```

2. 封装新版本到不可变目录（若目标版本目录已存在则报错 `SEALED_VERSION_ALREADY_EXISTS` 拒绝覆写）：

```sh
bash scripts/seal-wasm-chip.sh chips/inference-sse-decode-chip --seal chips/sealed
```

3. 执行 `bash scripts/install-global-appsdk.sh` 时，所有已封测芯片随同 `appsdk`、`project-memory` 与分发 Skills 一起原子安装到 `~/.local/share/appsdk/chips/sealed/`。
