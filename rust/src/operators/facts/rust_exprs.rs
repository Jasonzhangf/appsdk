//! Pure `syn` expression helpers for chain specs, iterator origins, and fn body slicing.

use super::model::SourceLang;
use super::policy::{chain_kind_is_static, is_iter_origin_method};
use super::tokenize::extract_balanced;

pub(super) fn receiver_has_iter_origin(expr: &syn::Expr) -> bool {
    match expr {
        syn::Expr::MethodCall(mc) => {
            is_iter_origin_method(&mc.method.to_string()) || receiver_has_iter_origin(&mc.receiver)
        }
        syn::Expr::Paren(p) => receiver_has_iter_origin(&p.expr),
        syn::Expr::Group(g) => receiver_has_iter_origin(&g.expr),
        _ => false,
    }
}

pub(super) fn slice_fn_sig_and_body(
    src: &str,
    fn_byte: usize,
    close_byte: usize,
) -> (String, String) {
    if fn_byte >= src.len() || close_byte <= fn_byte || close_byte >= src.len() {
        return (String::new(), String::new());
    }
    let slice = &src[fn_byte..=close_byte];
    let mut paren = 0usize;
    for (idx, &b) in slice.as_bytes().iter().enumerate() {
        match b {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'{' if paren == 0 => {
                let sig = slice[..idx]
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let body = extract_balanced(slice, idx, b'{', b'}', SourceLang::Rust)
                    .map(|(b, _)| b)
                    .unwrap_or_default();
                return (sig, body);
            }
            _ => {}
        }
    }
    (String::new(), String::new())
}

pub(super) fn parse_chain_call(
    call: &syn::ExprCall,
) -> Option<(String, String, Vec<String>, bool)> {
    let syn::Expr::Path(ep) = &*call.func else {
        return None;
    };
    let segs: Vec<String> = ep
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    let (chain_type, is_static) = segs
        .iter()
        .find_map(|s| chain_kind_is_static(s).map(|st| (s.clone(), st)))?;
    let method = segs.last().cloned().unwrap_or_default();
    let (name, stages) = if is_static {
        let mut st = Vec::new();
        call.args
            .iter()
            .for_each(|a| collect_chip_new_names(a, &mut st));
        let label = call
            .args
            .first()
            .and_then(first_str_lit)
            .unwrap_or_else(|| chain_type.clone());
        (label, st)
    } else {
        (
            format!("{chain_type}::{method}"),
            call.args.iter().filter_map(expr_label).collect(),
        )
    };
    Some((name, chain_type, stages, is_static))
}

fn first_str_lit(expr: &syn::Expr) -> Option<String> {
    if let syn::Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Str(s),
        ..
    }) = expr
    {
        Some(s.value())
    } else {
        None
    }
}

fn expr_label(expr: &syn::Expr) -> Option<String> {
    match expr {
        syn::Expr::Path(ep) => ep.path.segments.last().map(|s| s.ident.to_string()),
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(s),
            ..
        }) => Some(s.value()),
        syn::Expr::Call(ec) => expr_label(&ec.func),
        _ => None,
    }
}

fn collect_chip_new_names(expr: &syn::Expr, out: &mut Vec<String>) {
    match expr {
        syn::Expr::Array(arr) => arr
            .elems
            .iter()
            .for_each(|e| collect_chip_new_names(e, out)),
        syn::Expr::Reference(r) => collect_chip_new_names(&r.expr, out),
        syn::Expr::Call(call) => {
            if let syn::Expr::Path(ep) = &*call.func {
                if ep
                    .path
                    .segments
                    .iter()
                    .any(|s| s.ident == "Chip" || s.ident == "new")
                {
                    if let Some(name) = call.args.first().and_then(first_str_lit) {
                        out.push(name);
                    }
                }
            }
        }
        _ => {}
    }
}
