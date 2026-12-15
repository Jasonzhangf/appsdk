# AppSDK Sealed WASM Chips

本目录承载吸收进 AppSDK 的通用高价值 Chip 及其标准 WASM 封测入口。

## 准入与封测流程

1. 所有拟吸收的 Chip 必须先满足 [Chip 算子规格 §6–7](../sdk-skill-sources/appsdk-project-governance/references/chip-spec.md#6-后续吸收规则absorption-lifecycle) 的泛化性门禁与 `appsdk-chip-wasm/v1` 标准 ABI。
2. 在 `chips/<chip-id>/` 下建立独立隔离包（含独立 `[workspace]`、`Cargo.toml`、`src/` 与 `conformance.json`）。
3. 执行标准封测：

```sh
bash scripts/seal-wasm-chip.sh chips/examples/rule-gate-chip
```

4. 封测全部通过后，封装发布到不可变版本目录（禁止覆写已有版本）：

```sh
bash scripts/seal-wasm-chip.sh chips/examples/rule-gate-chip --seal chips/sealed
```
