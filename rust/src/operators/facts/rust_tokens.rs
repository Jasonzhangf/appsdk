//! Lightweight Rust source-token locator and `syn` type/use formatters
//! (avoids needing `proc-macro2/span-locations` or `quote`).

use super::comments::{
    is_rust_char_literal_end, rust_raw_string_hashes, scan_block_comment_end, skip_line_end,
    skip_quoted, skip_rust_raw_string,
};
use super::tokenize::{is_ident_continue, is_ident_start};

#[derive(Clone, Debug)]
pub(super) struct TokLoc {
    pub text: String,
    pub byte_pos: usize,
    pub line: usize,
}

pub(super) struct SourceLocator<'a> {
    pub src: &'a str,
    lines: Vec<&'a str>,
    pub tokens: Vec<TokLoc>,
    cursor: usize,
}

impl<'a> SourceLocator<'a> {
    pub fn new(src: &'a str) -> Self {
        let lines: Vec<&'a str> = src.lines().collect();
        let tokens = lex_rust_code_tokens(src);
        Self {
            src,
            lines,
            tokens,
            cursor: 0,
        }
    }

    pub fn line_snippet(&self, line: usize) -> String {
        self.lines
            .get(line.saturating_sub(1))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    pub fn find_next_pair(&mut self, kw: &str, ident: &str) -> Option<(usize, usize)> {
        let mut i = self.cursor;
        while i + 1 < self.tokens.len() {
            if self.tokens[i].text == kw && self.tokens[i + 1].text == ident {
                let hit = (self.tokens[i].line, self.tokens[i].byte_pos);
                self.cursor = i + 2;
                return Some(hit);
            }
            i += 1;
        }
        None
    }

    pub fn find_next_from(&self, start_byte: usize, text: &str) -> Option<(usize, usize)> {
        self.tokens
            .iter()
            .find(|t| t.byte_pos >= start_byte && t.text == text)
            .map(|t| (t.line, t.byte_pos))
    }

    pub fn find_next_keyword_advance(&mut self, text: &str) -> Option<(usize, usize)> {
        let mut i = self.cursor;
        while i < self.tokens.len() {
            if self.tokens[i].text == text {
                let hit = (self.tokens[i].line, self.tokens[i].byte_pos);
                self.cursor = i + 1;
                return Some(hit);
            }
            i += 1;
        }
        None
    }

    pub fn peek_line_near(&self, text: &str) -> usize {
        self.tokens[self.cursor..]
            .iter()
            .find(|t| t.text == text)
            .or_else(|| self.tokens.iter().find(|t| t.text == text))
            .map_or(1, |t| t.line)
    }

    pub fn find_fn_body_span(&mut self, name: &str) -> Option<(usize, usize, usize, usize)> {
        let (fn_line, fn_byte) = self.find_next_pair("fn", name)?;
        let name_end = self.tokens[self.cursor - 1].byte_pos + name.len();
        Some(locate_fn_close(self.src, name_end, fn_line, fn_byte))
    }

    pub fn cursor_byte(&self) -> usize {
        self.tokens.get(self.cursor).map_or(0, |t| t.byte_pos)
    }
}

fn locate_fn_close(
    src: &str,
    mut j: usize,
    fn_line: usize,
    fn_byte: usize,
) -> (usize, usize, usize, usize) {
    let bytes = src.as_bytes();
    let mut paren = 0usize;
    while j < bytes.len() {
        match bytes[j] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'{' if paren == 0 => {
                if let Some((_, close_pos)) = super::tokenize::extract_balanced(
                    src,
                    j,
                    b'{',
                    b'}',
                    super::model::SourceLang::Rust,
                ) {
                    let end_line = super::comments::line_number_at(src, close_pos);
                    return (fn_line, end_line, fn_byte, close_pos);
                }
                return (fn_line, fn_line, fn_byte, j);
            }
            b';' if paren == 0 => return (fn_line, fn_line, fn_byte, j),
            _ => {}
        }
        j += 1;
    }
    (fn_line, fn_line, fn_byte, fn_byte)
}

fn skip_rust_trivia(bytes: &[u8], i: usize, line: &mut usize) -> Option<usize> {
    let b = bytes[i];
    if b == b'\n' {
        *line += 1;
        return Some(i + 1);
    }
    if b.is_ascii_whitespace() {
        return Some(i + 1);
    }
    if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
        return Some(skip_line_end(bytes, i + 2));
    }
    if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
        return Some(scan_block_comment_end(bytes, i + 2, true, Some(line), None).0);
    }
    skip_rust_literal(bytes, i, line)
}

fn skip_rust_literal(bytes: &[u8], i: usize, line: &mut usize) -> Option<usize> {
    let b = bytes[i];
    if b == b'r' || b == b'b' {
        if let Some((body_start, hashes)) = rust_raw_string_hashes(bytes, i) {
            return Some(skip_rust_raw_string(bytes, body_start, hashes, line));
        }
    }
    if b == b'"' {
        return Some(skip_quoted(bytes, i, b'"', true, line));
    }
    if b == b'\'' {
        return Some(is_rust_char_literal_end(bytes, i).unwrap_or(i + 1));
    }
    None
}

fn lex_rust_code_tokens(src: &str) -> Vec<TokLoc> {
    let bytes = src.as_bytes();
    let (mut i, mut line, mut out) = (0usize, 1usize, Vec::new());
    while i < bytes.len() {
        if let Some(next_i) = skip_rust_trivia(bytes, i, &mut line) {
            i = next_i;
            continue;
        }
        if is_ident_start(bytes[i]) {
            let (start, tok_line) = (i, line);
            i += 1;
            while i < bytes.len() && is_ident_continue(bytes[i]) {
                i += 1;
            }
            out.push(TokLoc {
                text: String::from_utf8_lossy(&bytes[start..i]).into_owned(),
                byte_pos: start,
                line: tok_line,
            });
            continue;
        }
        i += 1;
    }
    out
}

pub(super) fn format_syn_path(path: &syn::Path) -> String {
    let prefix = if path.leading_colon.is_some() {
        "::"
    } else {
        ""
    };
    let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    format!("{prefix}{}", segs.join("::"))
}

pub(super) fn format_syn_type(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(tp) => {
            let base = format_syn_path(&tp.path);
            let last_args = tp.path.segments.last().map(|s| &s.arguments);
            match last_args {
                Some(syn::PathArguments::AngleBracketed(ab)) => {
                    let parts: Vec<String> = ab
                        .args
                        .iter()
                        .map(|a| match a {
                            syn::GenericArgument::Type(t) => format_syn_type(t),
                            syn::GenericArgument::Lifetime(lt) => format!("'{}", lt.ident),
                            _ => "_".into(),
                        })
                        .collect();
                    format!("{base}<{}>", parts.join(", "))
                }
                _ => base,
            }
        }
        syn::Type::Reference(r) => {
            let lt = r
                .lifetime
                .as_ref()
                .map(|l| format!("'{} ", l.ident))
                .unwrap_or_default();
            let mut_kw = if r.mutability.is_some() { "mut " } else { "" };
            format!("&{lt}{mut_kw}{}", format_syn_type(&r.elem))
        }
        syn::Type::Slice(s) => format!("[{}]", format_syn_type(&s.elem)),
        syn::Type::Array(a) => format!("[{}; _]", format_syn_type(&a.elem)),
        syn::Type::Tuple(t) => {
            let parts: Vec<String> = t.elems.iter().map(format_syn_type).collect();
            format!("({})", parts.join(", "))
        }
        syn::Type::BareFn(_) => "fn(...)".into(),
        syn::Type::ImplTrait(_) => "impl ...".into(),
        syn::Type::TraitObject(_) => "dyn ...".into(),
        _ => "_".into(),
    }
}

pub(super) fn format_use_tree(tree: &syn::UseTree) -> String {
    match tree {
        syn::UseTree::Path(p) => format!("{}::{}", p.ident, format_use_tree(&p.tree)),
        syn::UseTree::Name(n) => n.ident.to_string(),
        syn::UseTree::Rename(r) => format!("{} as {}", r.ident, r.rename),
        syn::UseTree::Glob(_) => "*".into(),
        syn::UseTree::Group(g) => {
            let items: Vec<String> = g.items.iter().map(format_use_tree).collect();
            format!("{{{}}}", items.join(", "))
        }
    }
}

pub(super) fn is_cfg_test_attr(attr: &syn::Attribute) -> bool {
    if !attr.path().is_ident("cfg") {
        return false;
    }
    let mut found = false;
    let _ = attr.parse_nested_meta(|meta| {
        if meta.path.is_ident("test") {
            found = true;
        }
        Ok(())
    });
    found
}

pub(super) fn is_test_fn_attr(attr: &syn::Attribute) -> bool {
    let segs: Vec<String> = attr
        .path()
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    matches!(segs.last().map(String::as_str), Some("test"))
}

pub(super) fn is_compile_chips_attr(attr: &syn::Attribute) -> bool {
    attr.path()
        .segments
        .last()
        .is_some_and(|s| s.ident == "compile_chips")
}

pub(super) fn is_allow_attr(attr: &syn::Attribute) -> bool {
    attr.path().is_ident("allow")
}

pub(super) fn format_allow_attr(attr: &syn::Attribute) -> String {
    let mut lints = Vec::new();
    let _ = attr.parse_nested_meta(|meta| {
        lints.push(format_syn_path(&meta.path));
        Ok(())
    });
    let prefix = match attr.style {
        syn::AttrStyle::Inner(_) => "#!",
        syn::AttrStyle::Outer => "#",
    };
    if lints.is_empty() {
        format!("{prefix}[allow(...)]")
    } else {
        format!("{prefix}[allow({})]", lints.join(", "))
    }
}
