//! `syn`-based Rust AST fact extractor producing accurate `SourceFileFacts`.

use super::comments::{extract_markers_from_comments, prod_line_count};
use super::lexical;
use super::model::{
    AllowAttrHit, ChainSpecFact, ControlFlowHit, FunctionFact, ImportFact, IterSearchHit,
    SourceFileFacts, SourceLang, StructFact,
};
use super::policy::{hash_tokens, is_iter_search_method, is_test_path, total_line_count};
use super::rust_exprs::{parse_chain_call, receiver_has_iter_origin, slice_fn_sig_and_body};
use super::rust_tokens::{
    format_allow_attr, format_syn_type, format_use_tree, is_allow_attr, is_cfg_test_attr,
    is_compile_chips_attr, is_test_fn_attr, SourceLocator,
};
use super::tokenize::normalize_code_tokens;
use syn::visit::{self, Visit};

#[derive(Clone, Debug)]
pub struct RustFnMeta {
    pub name: String,
    pub line: usize,
    pub end_line: usize,
    pub is_pub: bool,
    pub is_test: bool,
    pub is_compile_chips: bool,
    pub signature: String,
    pub body: String,
}

#[derive(Clone, Debug)]
pub struct RustParsedExtras {
    pub fn_metas: Vec<RustFnMeta>,
}

pub fn extract_rust_structs(text: &str) -> Option<Vec<StructFact>> {
    let file = syn::parse_file(text).ok()?;
    let mut locator = SourceLocator::new(text);
    let mut out = Vec::new();
    for item in &file.items {
        collect_structs_from_item(item, &mut locator, &mut out);
    }
    Some(out)
}

fn collect_structs_from_item(
    item: &syn::Item,
    locator: &mut SourceLocator<'_>,
    out: &mut Vec<StructFact>,
) {
    match item {
        syn::Item::Struct(s) => {
            let name = s.ident.to_string();
            let line = locator
                .find_next_pair("struct", &name)
                .map_or(1, |(l, _)| l);
            out.push(StructFact {
                name,
                line,
                is_pub: matches!(s.vis, syn::Visibility::Public(_)),
                fields: extract_struct_fields(&s.fields),
            });
        }
        syn::Item::Mod(m) => {
            if let Some((_, items)) = &m.content {
                for sub in items {
                    collect_structs_from_item(sub, locator, out);
                }
            }
        }
        _ => {}
    }
}

fn extract_struct_fields(fields: &syn::Fields) -> Vec<(String, String)> {
    match fields {
        syn::Fields::Named(named) => named
            .named
            .iter()
            .filter_map(|f| Some((f.ident.as_ref()?.to_string(), format_syn_type(&f.ty))))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn extract_rust_facts(rel_path: &str, text: &str) -> SourceFileFacts {
    extract_rust_facts_strict(rel_path, text)
        .map(|(f, _)| f)
        .unwrap_or_else(|_| lexical::extract_lexical_facts(rel_path, text, SourceLang::Rust))
}

pub fn extract_rust_facts_with_meta(
    rel_path: &str,
    text: &str,
) -> (SourceFileFacts, RustParsedExtras) {
    match extract_rust_facts_strict(rel_path, text) {
        Ok((facts, fn_metas)) => (facts, RustParsedExtras { fn_metas }),
        Err(_) => (
            lexical::extract_lexical_facts(rel_path, text, SourceLang::Rust),
            RustParsedExtras {
                fn_metas: Vec::new(),
            },
        ),
    }
}

pub fn extract_rust_facts_strict(
    rel_path: &str,
    text: &str,
) -> Result<(SourceFileFacts, Vec<RustFnMeta>), String> {
    let file = syn::parse_file(text).map_err(|e| format!("syn parse failed: {e}"))?;
    let (tables, chips, has_circuit_pure) = extract_markers_from_comments(text, SourceLang::Rust);
    let path_is_test = is_test_path(rel_path);
    let mut visitor = RustFactVisitor {
        locator: SourceLocator::new(text),
        src: text,
        in_test: path_is_test,
        in_pure_fn: has_circuit_pure,
        functions: Vec::new(),
        fn_metas: Vec::new(),
        structs: Vec::new(),
        imports: Vec::new(),
        chains: Vec::new(),
        control_flow_hits: Vec::new(),
        iter_search_hits: Vec::new(),
        allow_attrs: Vec::new(),
    };
    file.attrs.iter().for_each(|a| visitor.record_allow(a));
    visitor.visit_file(&file);
    let facts = SourceFileFacts {
        path: rel_path.to_string(),
        lang: SourceLang::Rust,
        total_loc: total_line_count(text),
        prod_loc: prod_line_count(text, SourceLang::Rust),
        is_test: path_is_test,
        has_circuit_pure,
        tables,
        chips,
        chains: visitor.chains,
        functions: visitor.functions,
        structs: visitor.structs,
        imports: visitor.imports,
        control_flow_hits: visitor.control_flow_hits,
        iter_search_hits: visitor.iter_search_hits,
        allow_attrs: visitor.allow_attrs,
    };
    Ok((facts, visitor.fn_metas))
}

struct RustFactVisitor<'a> {
    locator: SourceLocator<'a>,
    src: &'a str,
    in_test: bool,
    in_pure_fn: bool,
    functions: Vec<FunctionFact>,
    fn_metas: Vec<RustFnMeta>,
    structs: Vec<StructFact>,
    imports: Vec<ImportFact>,
    chains: Vec<ChainSpecFact>,
    control_flow_hits: Vec<ControlFlowHit>,
    iter_search_hits: Vec<IterSearchHit>,
    allow_attrs: Vec<AllowAttrHit>,
}

impl<'a> RustFactVisitor<'a> {
    fn record_allow(&mut self, attr: &syn::Attribute) {
        if is_allow_attr(attr) {
            self.allow_attrs.push(AllowAttrHit {
                attr: format_allow_attr(attr),
                line: self.locator.peek_line_near("allow"),
                in_test: self.in_test,
            });
        }
    }

    fn record_cf(&mut self, kind: &str) {
        let line = self
            .locator
            .find_next_keyword_advance(kind)
            .map_or(1, |(l, _)| l);
        self.control_flow_hits.push(ControlFlowHit {
            kind: kind.to_string(),
            line,
            in_test: self.in_test,
            in_pure_fn: self.in_pure_fn,
            snippet: self.locator.line_snippet(line),
        });
    }

    fn record_fn(
        &mut self,
        sig: &syn::Signature,
        vis: &syn::Visibility,
        attrs: &[syn::Attribute],
        block: &syn::Block,
    ) {
        let name = sig.ident.to_string();
        let prev_test = self.in_test;
        let is_test = prev_test
            || attrs
                .iter()
                .any(|a| is_cfg_test_attr(a) || is_test_fn_attr(a));
        let is_compile_chips = attrs.iter().any(is_compile_chips_attr);
        self.in_test = is_test;
        attrs.iter().for_each(|a| self.record_allow(a));

        let (line, end_line, fn_b, close_b) = self
            .locator
            .find_fn_body_span(&name)
            .unwrap_or((1, 1, 0, 0));
        let (signature, body) = slice_fn_sig_and_body(self.src, fn_b, close_b);
        let tokens = normalize_code_tokens(&body, SourceLang::Rust);
        self.functions.push(FunctionFact {
            name: name.clone(),
            line,
            end_line,
            is_pub: matches!(vis, syn::Visibility::Public(_)),
            is_test,
            body_token_count: tokens.len(),
            body_hash: hash_tokens(&tokens),
            normalized_tokens: tokens,
        });
        self.fn_metas.push(RustFnMeta {
            name,
            line,
            end_line,
            is_pub: matches!(vis, syn::Visibility::Public(_)),
            is_test,
            is_compile_chips,
            signature,
            body,
        });
        visit::visit_block(self, block);
        self.in_test = prev_test;
    }
}

impl<'ast, 'a> Visit<'ast> for RustFactVisitor<'a> {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let prev = self.in_test;
        self.in_test |= node.attrs.iter().any(is_cfg_test_attr);
        node.attrs.iter().for_each(|a| self.record_allow(a));
        let _ = self.locator.find_next_pair("mod", &node.ident.to_string());
        visit::visit_item_mod(self, node);
        self.in_test = prev;
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        self.record_fn(&node.sig, &node.vis, &node.attrs, &node.block);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        self.record_fn(&node.sig, &node.vis, &node.attrs, &node.block);
    }

    fn visit_item_struct(&mut self, node: &'ast syn::ItemStruct) {
        node.attrs.iter().for_each(|a| self.record_allow(a));
        let name = node.ident.to_string();
        let line = self
            .locator
            .find_next_pair("struct", &name)
            .map_or(1, |(l, _)| l);
        self.structs.push(StructFact {
            name,
            line,
            is_pub: matches!(node.vis, syn::Visibility::Public(_)),
            fields: extract_struct_fields(&node.fields),
        });
    }

    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        node.attrs.iter().for_each(|a| self.record_allow(a));
        let line = self
            .locator
            .find_next_keyword_advance("use")
            .map_or(1, |(l, _)| l);
        self.imports.push(ImportFact {
            target: format_use_tree(&node.tree),
            line,
            is_pub_use: !matches!(node.vis, syn::Visibility::Inherited),
        });
    }

    fn visit_expr_if(&mut self, node: &'ast syn::ExprIf) {
        self.record_cf("if");
        visit::visit_expr_if(self, node);
    }

    fn visit_expr_match(&mut self, node: &'ast syn::ExprMatch) {
        self.record_cf("match");
        visit::visit_expr_match(self, node);
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.record_cf("for");
        visit::visit_expr_for_loop(self, node);
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.record_cf("while");
        visit::visit_expr_while(self, node);
    }

    fn visit_expr_loop(&mut self, node: &'ast syn::ExprLoop) {
        self.record_cf("loop");
        visit::visit_expr_loop(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if let Some((name, chain_type, stages, is_static_chain)) = parse_chain_call(node) {
            let line = self.locator.peek_line_near(&chain_type);
            self.chains.push(ChainSpecFact {
                name,
                kind: chain_type,
                stages,
                line,
                is_static_chain,
            });
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        let method = node.method.to_string();
        if is_iter_search_method(&method) && receiver_has_iter_origin(&node.receiver) {
            let line = self
                .locator
                .find_next_from(self.locator.cursor_byte(), &method)
                .map_or_else(|| self.locator.peek_line_near(&method), |(l, _)| l);
            self.iter_search_hits.push(IterSearchHit {
                method,
                line,
                in_test: self.in_test,
                snippet: self.locator.line_snippet(line),
            });
        }
        visit::visit_expr_method_call(self, node);
    }
}
