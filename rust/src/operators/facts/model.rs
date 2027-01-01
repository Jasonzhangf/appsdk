//! Pure data contract for extracted source file facts.
//!
//! Keep this module free of I/O, parsing logic, and policy branching.

use serde::{Deserialize, Serialize};

/// Classified programming language for a scanned source file.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceLang {
    Rust,
    TypeScript,
    JavaScript,
    Python,
    Shell,
    PowerShell,
    Other,
}

/// Complete fact snapshot extracted from a single source file.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFileFacts {
    pub path: String,
    pub lang: SourceLang,
    pub total_loc: usize,
    pub prod_loc: usize,
    pub is_test: bool,
    pub has_circuit_pure: bool,
    pub tables: Vec<TableDeclFact>,
    pub chips: Vec<ChipDeclFact>,
    pub chains: Vec<ChainSpecFact>,
    pub functions: Vec<FunctionFact>,
    pub structs: Vec<StructFact>,
    pub imports: Vec<ImportFact>,
    pub control_flow_hits: Vec<ControlFlowHit>,
    pub iter_search_hits: Vec<IterSearchHit>,
    pub allow_attrs: Vec<AllowAttrHit>,
}

/// Extracted `@table:<kind>` declaration metadata.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableDeclFact {
    pub id: Option<String>,
    pub kind: String,
    pub object: Option<String>,
    pub module: Option<String>,
    pub symbol: Option<String>,
    pub fields: Vec<String>,
    pub row_count: usize,
    pub line: usize,
    pub raw_header: String,
}

/// Extracted `// @chip:*` or chip registration fact.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChipDeclFact {
    pub name: String,
    pub kind: String,
    pub is_pure: bool,
    pub line: usize,
    pub signature: Option<String>,
    pub module_path: Option<String>,
}

/// Extracted `StaticChain` / composite chain specification fact.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainSpecFact {
    pub name: String,
    pub kind: String,
    pub stages: Vec<String>,
    pub line: usize,
    pub is_static_chain: bool,
}

/// Discrete control-flow occurrence (`if/else`, `match`/`switch`, `for`, `while`, etc.).
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlFlowHit {
    pub kind: String,
    pub line: usize,
    pub in_test: bool,
    pub in_pure_fn: bool,
    pub snippet: String,
}

/// Iterator search method occurrence (e.g., `.iter().find(...)`, `.position(...)`).
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IterSearchHit {
    pub method: String,
    pub line: usize,
    pub in_test: bool,
    pub snippet: String,
}

/// Extracted function metadata and normalized body representation for reuse analysis.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionFact {
    pub name: String,
    pub line: usize,
    pub end_line: usize,
    pub is_pub: bool,
    pub is_test: bool,
    pub body_token_count: usize,
    pub body_hash: String,
    pub normalized_tokens: Vec<String>,
}

/// Extracted struct declaration and field `(name, type)` pairs.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructFact {
    pub name: String,
    pub line: usize,
    pub is_pub: bool,
    pub fields: Vec<(String, String)>,
}

/// Extracted import / `use` declaration fact.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportFact {
    pub target: String,
    pub line: usize,
    pub is_pub_use: bool,
}

/// Extracted `#[allow(...)]` or equivalent suppression attribute hit.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowAttrHit {
    pub attr: String,
    pub line: usize,
    pub in_test: bool,
}
