//! Lightweight lexical source-fact extractor for TypeScript, JavaScript, Python,
//! Shell, PowerShell, and fallback Rust/Other files.

use super::comments::{extract_markers_from_comments, prod_line_count};
pub use super::lexical_ts::extract_ts_functions_with_sig;
use super::model::{
    AllowAttrHit, ControlFlowHit, FunctionFact, ImportFact, IterSearchHit, SourceFileFacts,
    SourceLang,
};
use super::policy::{control_keywords_for, is_test_path, is_ts_or_js, total_line_count};

pub fn extract_lexical_facts(rel_path: &str, text: &str, lang: SourceLang) -> SourceFileFacts {
    let (tables, chips, has_circuit_pure) = extract_markers_from_comments(text, lang);
    let is_test = is_test_path(rel_path);
    let functions = if is_ts_or_js(lang) {
        extract_ts_functions_with_sig(text, lang, is_test, true)
            .into_iter()
            .map(|(f, _)| f)
            .collect()
    } else if lang == SourceLang::Python {
        extract_py_functions(text, is_test)
    } else if lang == SourceLang::Shell {
        extract_sh_functions(text, is_test)
    } else {
        Vec::new()
    };
    let imports = extract_imports(text, lang);
    let (control_flow_hits, iter_search_hits, allow_attrs) =
        extract_line_hits(text, lang, is_test, has_circuit_pure);

    SourceFileFacts {
        path: rel_path.to_string(),
        lang,
        total_loc: total_line_count(text),
        prod_loc: prod_line_count(text, lang),
        is_test,
        has_circuit_pure,
        tables,
        chips,
        chains: Vec::new(),
        functions,
        structs: Vec::new(),
        imports,
        control_flow_hits,
        iter_search_hits,
        allow_attrs,
    }
}

fn extract_py_functions(text: &str, is_test: bool) -> Vec<FunctionFact> {
    let mut out = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let t = line.trim();
        let rest = t
            .strip_prefix("async def ")
            .or_else(|| t.strip_prefix("def "));
        if let Some(after) = rest {
            let name: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                out.push(FunctionFact {
                    is_pub: !name.starts_with('_'),
                    name,
                    line: idx + 1,
                    end_line: idx + 1,
                    is_test,
                    body_token_count: 0,
                    body_hash: String::new(),
                    normalized_tokens: Vec::new(),
                });
            }
        }
    }
    out
}

fn extract_sh_functions(text: &str, is_test: bool) -> Vec<FunctionFact> {
    let mut out = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let t = line.trim();
        let name = if let Some(after) = t.strip_prefix("function ") {
            after.split([' ', '(']).next().unwrap_or("").to_string()
        } else if let Some((lhs, rhs)) = t.split_once("()") {
            if rhs.trim().starts_with('{')
                && lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                lhs.trim().to_string()
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        if !name.is_empty() {
            out.push(FunctionFact {
                name,
                line: idx + 1,
                end_line: idx + 1,
                is_pub: true,
                is_test,
                body_token_count: 0,
                body_hash: String::new(),
                normalized_tokens: Vec::new(),
            });
        }
    }
    out
}

fn extract_imports(text: &str, lang: SourceLang) -> Vec<ImportFact> {
    let mut out = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let t = line.trim();
        let target = if is_ts_or_js(lang) && t.starts_with("import ") {
            Some(t.to_string())
        } else if lang == SourceLang::Python && (t.starts_with("import ") || t.starts_with("from "))
        {
            Some(t.to_string())
        } else if lang == SourceLang::Shell && (t.starts_with("source ") || t.starts_with(". ")) {
            Some(t.to_string())
        } else if lang == SourceLang::Rust && (t.starts_with("use ") || t.starts_with("pub use ")) {
            Some(t.to_string())
        } else {
            None
        };
        if let Some(target) = target {
            out.push(ImportFact {
                is_pub_use: t.starts_with("pub use "),
                target,
                line: idx + 1,
            });
        }
    }
    out
}

fn is_allow_directive(t: &str) -> bool {
    t.contains("eslint-disable")
        || t.contains("@ts-ignore")
        || t.contains("@ts-expect-error")
        || t.contains("noqa")
        || t.contains("shellcheck disable")
        || t.starts_with("#[allow(")
        || t.starts_with("#![allow(")
}

fn match_control_kw<'a>(t: &str, cf_kws: &[&'a str]) -> Option<&'a str> {
    for kw in cf_kws {
        if let Some(rest) = t.strip_prefix(kw) {
            if rest.is_empty() || !rest.as_bytes()[0].is_ascii_alphanumeric() {
                return Some(kw);
            }
        }
    }
    None
}

fn push_iter_hits(t: &str, line: usize, in_test: bool, out: &mut Vec<IterSearchHit>) {
    for m in ["find(", "some(", "findIndex(", "any(", "position("] {
        if t.contains(&format!(".{m}")) {
            out.push(IterSearchHit {
                method: m.trim_end_matches('(').to_string(),
                line,
                in_test,
                snippet: t.to_string(),
            });
        }
    }
}

fn extract_line_hits(
    text: &str,
    lang: SourceLang,
    in_test: bool,
    in_pure_fn: bool,
) -> (Vec<ControlFlowHit>, Vec<IterSearchHit>, Vec<AllowAttrHit>) {
    let cf_kws = control_keywords_for(lang);
    let (mut cf, mut iter_hits, mut allows) = (Vec::new(), Vec::new(), Vec::new());

    for (idx, line) in text.lines().enumerate() {
        let t = line.trim();
        let line_no = idx + 1;
        if is_allow_directive(t) {
            allows.push(AllowAttrHit {
                attr: t.to_string(),
                line: line_no,
                in_test,
            });
        }
        if t.starts_with("//") || t.starts_with('#') || t.starts_with("/*") {
            continue;
        }
        if let Some(kw) = match_control_kw(t, cf_kws) {
            cf.push(ControlFlowHit {
                kind: kw.to_string(),
                line: line_no,
                in_test,
                in_pure_fn,
                snippet: t.to_string(),
            });
        }
        push_iter_hits(t, line_no, in_test, &mut iter_hits);
    }
    (cf, iter_hits, allows)
}
