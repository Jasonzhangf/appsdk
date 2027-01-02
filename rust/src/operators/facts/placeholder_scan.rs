//! Pure in-memory scanner for placeholder, mock, stub, and internal-test-mock findings.

use super::mask::mask_non_code_and_cfg_test;
use super::model::SourceLang;
use super::placeholder_policy::*;
use super::policy::{detect_lang, uses_hash_comments};
use super::tokenize::{
    is_ident_continue, is_ident_start, read_ident, skip_ws, strip_comments_preserving_strings,
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct PlaceholderFinding {
    pub kind: &'static str,
    pub file: String,
    pub line: usize,
    pub symbol: String,
    pub detail: String,
    pub remediation: String,
}

#[derive(Default)]
struct ScanState {
    depths: Vec<i32>,
    pending_sig: bool,
    open_fn: Option<(usize, String, bool, bool)>,
}

struct Ctx<'a> {
    rel: &'a str,
    ln: usize,
    raw: &'a str,
    m: &'a str,
    u: &'a str,
}

fn emit(out: &mut Vec<PlaceholderFinding>, kind: &'static str, file: &str, line: usize, sym: &str) {
    let (detail, remediation) = (format!("{kind}: {sym}"), remediation_for(kind).into());
    out.push(PlaceholderFinding {
        kind,
        file: file.into(),
        line,
        symbol: sym.into(),
        detail,
        remediation,
    });
}

fn b_ok(s: &str, i: Option<usize>) -> bool {
    i.and_then(|k| s.as_bytes().get(k))
        .is_none_or(|b| !is_ident_continue(*b))
}

fn call_arg<'a>(u: &'a str, pfx: &str) -> Option<&'a str> {
    let r = &u[u.find(pfx)? + pfx.len()..];
    Some(&r[..r.find(')').unwrap_or(r.len())])
}

fn scan_stubs(c: &Ctx<'_>, out: &mut Vec<PlaceholderFinding>) {
    let mk = STUB_CODE_MARKERS.iter().find_map(|&(n, e, s)| {
        let p = c.m.find(n)?;
        (b_ok(c.m, p.checked_sub(1)) && (!e || b_ok(c.m, Some(p + n.len())))).then_some(s)
    });
    let cr = STUB_CALL_RULES.iter().find_map(|&(p, ns, s)| {
        let i = c.m.find(p)?;
        let low = call_arg(c.u, p)?.to_ascii_lowercase();
        (b_ok(c.m, i.checked_sub(1)) && ns.iter().any(|n| low.contains(n))).then_some(s)
    });
    if let Some(s) = mk.or(cr) {
        emit(out, KIND_UNIMPLEMENTED_STUB, c.rel, c.ln, s);
    }
}

fn skip_mods(s: &str) -> &str {
    let (b, mut pos) = (s.as_bytes(), skip_ws(s.as_bytes(), 0));
    while pos < b.len() {
        let (w, end) = read_ident(b, pos);
        if w == "pub" && b.get(skip_ws(b, end)) == Some(&b'(') {
            pos = skip_ws(
                b,
                b[end..]
                    .iter()
                    .position(|x| *x == b')')
                    .map_or(end, |o| end + o + 1),
            );
            continue;
        }
        if w.is_empty() || !is_decl_modifier(&w) {
            break;
        }
        pos = skip_ws(b, end);
    }
    &s[pos..]
}

fn decl_head(m: &str) -> Option<(String, String)> {
    let b = skip_mods(m.trim()).as_bytes();
    let (kw, after) = read_ident(b, 0);
    let pos = skip_ws(b, after);
    let (name, _) = read_ident(b, pos);
    ((is_decl_keyword(&kw) || kw == "def") && !name.is_empty() && is_ident_start(b[pos]))
        .then_some((kw, name))
}

fn check_field(c: &Ctx<'_>, part: &str, out: &mut Vec<PlaceholderFinding>) {
    let b = skip_mods(part.trim()).as_bytes();
    if b.first().is_none_or(|x| !is_ident_start(*x)) {
        return;
    }
    let (n, end) = read_ident(b, 0);
    let a = skip_ws(b, end);
    if b.get(a) == Some(&b':') && b.get(a + 1) != Some(&b':') && is_mock_field_name(&n) {
        emit(out, KIND_MOCK_PROD_SYMBOL, c.rel, c.ln, &n);
    }
}

fn scan_symbols(c: &Ctx<'_>, st: &mut ScanState, out: &mut Vec<PlaceholderFinding>) {
    let decl = decl_head(c.m);
    let is_st = decl
        .as_ref()
        .is_some_and(|(k, _)| k == "struct" || k == "interface");
    if let Some((_, n)) = decl.as_ref().filter(|(_, n)| is_mock_symbol_name(n)) {
        emit(out, KIND_MOCK_PROD_SYMBOL, c.rel, c.ln, n);
    }
    if is_st {
        let s =
            c.m.split_once('{')
                .map_or("", |(_, b)| b.split('}').next().unwrap_or(b));
        s.split([',', ';']).for_each(|p| check_field(c, p, out));
    } else if !st.depths.is_empty() && decl.is_none() {
        check_field(c, c.m, out);
    }
    let opens = c.m.bytes().filter(|x| *x == b'{').count() as i32;
    let delta = opens - c.m.bytes().filter(|x| *x == b'}').count() as i32;
    if is_st && opens > 0 {
        st.depths.push(delta);
    } else {
        st.depths.iter_mut().for_each(|d| *d += delta);
    }
    st.depths.retain(|d| *d > 0);
}

fn close_open_fn(c: &Ctx<'_>, st: &mut ScanState, out: &mut Vec<PlaceholderFinding>) {
    let Some((sl, n, sig, triv)) = st.open_fn.take() else {
        return;
    };
    let (ns, t) = (sig || has_stub_signal(c.raw), c.m.trim());
    let done_body = t.split('}').next().filter(|_| t.contains('}'));
    if let Some(b) = done_body.or((t == "pass").then_some("pass")) {
        let body = if b.trim().is_empty() && triv {
            "return;"
        } else {
            b.trim()
        };
        if ns && is_trivial_stub_body(body) {
            emit(out, KIND_UNIMPLEMENTED_STUB, c.rel, sl, &n);
        }
    } else if is_trivial_stub_body(t) {
        st.open_fn = Some((sl, n, ns, true));
    }
}

fn note_stub_comment(raw: &str, st: &mut ScanState) {
    let rt = raw.trim();
    let cmt = rt.starts_with("//") || rt.starts_with('#') || rt.starts_with("/*");
    let sig = cmt && has_stub_signal(rt);
    if let Some((_, _, ref mut fs, _)) = st.open_fn {
        *fs |= sig;
    } else {
        st.pending_sig |= sig;
    }
}

fn open_fn_stub(
    c: &Ctx<'_>,
    kw: &str,
    n: String,
    st: &mut ScanState,
    out: &mut Vec<PlaceholderFinding>,
) {
    let sig = std::mem::take(&mut st.pending_sig) || has_stub_signal(c.raw);
    let inl =
        c.m.split_once('{')
            .and_then(|(_, r)| r.split_once('}').map(|(i, _)| i));
    if let Some(b) = inl {
        if sig && is_trivial_stub_body(b) {
            emit(out, KIND_UNIMPLEMENTED_STUB, c.rel, c.ln, &n);
        }
    } else if c.m.contains('{') || (kw == "def" && c.m.trim_end().ends_with(':')) {
        st.open_fn = Some((c.ln, n, sig, false));
    }
}

fn scan_stub_body(c: &Ctx<'_>, st: &mut ScanState, out: &mut Vec<PlaceholderFinding>) {
    if c.m.trim().is_empty() {
        return note_stub_comment(c.raw, st);
    }
    if let Some((kw, n)) =
        decl_head(c.m).filter(|(k, _)| matches!(k.as_str(), "fn" | "function" | "def"))
    {
        return open_fn_stub(c, &kw, n, st, out);
    }
    st.pending_sig = false;
    close_open_fn(c, st, out);
}

fn id_after(s: &str, start: usize) -> Option<String> {
    let (b, mut pos) = (s.as_bytes(), skip_ws(s.as_bytes(), start));
    if matches!(b.get(pos), Some(b'{' | b'&')) {
        pos = skip_ws(b, pos + 1);
    }
    let (id, _) = read_ident(b, pos);
    (b.get(pos).is_some_and(|x| is_ident_start(*x)) && is_mock_import_name(&id)).then_some(id)
}

fn scan_fallbacks(c: &Ctx<'_>, out: &mut Vec<PlaceholderFinding>) {
    let fb = FALLBACK_OPS.iter().find_map(|&op| {
        c.m.match_indices(op)
            .find_map(|(p, _)| id_after(c.m, p + op.len()))
    });
    let uo = c.m.find("unwrap_or(").and_then(|p| id_after(c.m, p + 10));
    let uoe = c.m.find("unwrap_or_else(").and_then(|p| {
        c.m[p + 15..]
            .find("||")
            .and_then(|b| id_after(c.m, p + 17 + b))
    });
    if let Some(id) = fb.or(uo).or(uoe) {
        emit(out, KIND_MOCK_FALLBACK_WIRING, c.rel, c.ln, &id);
    }
}

fn mod_stem(u: &str) -> Option<&str> {
    let after = u.rsplit_once(" from ")?.1;
    let (b, q) = (
        after.as_bytes(),
        after
            .as_bytes()
            .iter()
            .position(|x| *x == b'\'' || *x == b'"')?,
    );
    let tail = &after[q + 1..];
    Some(file_stem_of(file_name_of(
        &tail[..tail.as_bytes().iter().position(|x| *x == b[q])?],
    )))
}

fn scan_imports(c: &Ctx<'_>, out: &mut Vec<PlaceholderFinding>) {
    let t = c.m.trim_start();
    let imp = t.starts_with("import ") || t.starts_with("use ") || t.starts_with("from ");
    if !(imp || (t.starts_with("export ") && t.contains(" from "))) {
        return;
    }
    let sep = |ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '$');
    let hit = mod_stem(c.u)
        .filter(|s| is_mock_module_stem(s))
        .or_else(|| c.m.split(sep).find(|s| is_mock_import_name(s)));
    if let Some(s) = hit {
        emit(out, KIND_MOCK_FALLBACK_WIRING, c.rel, c.ln, s);
    }
}

fn scan_test_mocks(c: &Ctx<'_>, out: &mut Vec<PlaceholderFinding>) {
    let hit = TEST_MOCK_CALLS.iter().find_map(|&pfx| {
        let tgt =
            c.m.find(pfx)
                .is_some_and(|p| b_ok(c.m, p.checked_sub(1)))
                .then(|| call_arg(c.u, pfx))??;
        is_internal_mock_target(tgt.split(',').next()?.trim()).then_some(pfx.trim_end_matches('('))
    });
    if let Some(sym) = hit {
        emit(out, KIND_TEST_INTERNAL_MOCK, c.rel, c.ln, sym);
    }
}

fn scan_line(c: &Ctx<'_>, st: &mut ScanState, is_test: bool, out: &mut Vec<PlaceholderFinding>) {
    if is_test {
        return scan_test_mocks(c, out);
    }
    scan_stubs(c, out);
    scan_stub_body(c, st, out);
    scan_symbols(c, st, out);
    scan_fallbacks(c, out);
    scan_imports(c, out);
}

fn strip_hash(s: &str, on: bool) -> &str {
    if on {
        s.split('#').next().unwrap_or(s)
    } else {
        s
    }
}

pub(crate) fn scan_file_placeholders(
    rel: &str,
    text: &str,
    is_test: bool,
) -> Vec<PlaceholderFinding> {
    if should_skip_path(rel) || !is_scannable_ext(rel) {
        return Vec::new();
    }
    let (mut out, lang) = (Vec::new(), detect_lang(rel));
    let is_hash = uses_hash_comments(lang);
    let masked = mask_non_code_and_cfg_test(text, lang == SourceLang::Rust);
    let uncom = strip_comments_preserving_strings(text, lang);
    let (ms, us): (Vec<_>, Vec<_>) = (masked.lines().collect(), uncom.lines().collect());
    if !is_test && is_mock_filename(rel) {
        emit(&mut out, KIND_MOCK_PROD_FILE, rel, 1, file_name_of(rel));
    }
    let mut st = ScanState::default();
    for (i, raw) in text.lines().enumerate() {
        let m = strip_hash(ms.get(i).copied().unwrap_or(""), is_hash);
        let u = strip_hash(us.get(i).copied().unwrap_or(""), is_hash);
        scan_line(
            &Ctx {
                rel,
                ln: i + 1,
                raw,
                m,
                u,
            },
            &mut st,
            is_test,
            &mut out,
        );
    }
    out
}
