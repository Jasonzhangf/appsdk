use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

enum Json {
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
    Other,
}

impl Json {
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, ch: u8) {
        self.skip_ws();
        assert_eq!(
            self.bytes.get(self.pos).copied(),
            Some(ch),
            "expected {}",
            ch as char
        );
        self.pos += 1;
    }

    fn parse_escape(&mut self) -> char {
        let esc = self.bytes[self.pos];
        self.pos += 1;
        match esc {
            b'"' | b'\\' | b'/' => esc as char,
            b'b' => '\u{0008}',
            b'f' => '\u{000C}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4]).expect("hex");
                self.pos += 4;
                let code = u32::from_str_radix(hex, 16).expect("unicode escape");
                char::from_u32(code).expect("unicode scalar")
            }
            other => panic!("invalid JSON escape: {}", other as char),
        }
    }

    fn parse_str(&mut self) -> String {
        self.expect(b'"');
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return out;
            }
            if b == b'\\' {
                self.pos += 1;
                out.push(self.parse_escape());
                continue;
            }
            let ch = std::str::from_utf8(&self.bytes[self.pos..])
                .expect("utf8 json")
                .chars()
                .next()
                .expect("char");
            out.push(ch);
            self.pos += ch.len_utf8();
        }
        panic!("unterminated JSON string");
    }

    fn parse_arr(&mut self) -> Vec<Json> {
        self.expect(b'[');
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return items;
        }
        loop {
            items.push(self.parse_val());
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return items;
                }
                other => panic!("expected ',' or ']' in JSON array, got {other:?}"),
            }
        }
    }

    fn parse_obj(&mut self) -> Vec<(String, Json)> {
        self.expect(b'{');
        let mut fields = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return fields;
        }
        loop {
            let key = self.parse_str();
            self.expect(b':');
            let val = self.parse_val();
            fields.push((key, val));
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return fields;
                }
                other => panic!("expected ',' or '}}' in JSON object, got {other:?}"),
            }
        }
    }

    fn skip_primitive(&mut self) {
        while self.pos < self.bytes.len()
            && !matches!(
                self.bytes[self.pos],
                b',' | b']' | b'}' | b' ' | b'\n' | b'\r' | b'\t'
            )
        {
            self.pos += 1;
        }
    }

    fn parse_val(&mut self) -> Json {
        match self.peek() {
            Some(b'"') => Json::Str(self.parse_str()),
            Some(b'[') => Json::Arr(self.parse_arr()),
            Some(b'{') => Json::Obj(self.parse_obj()),
            Some(_) => {
                self.skip_primitive();
                Json::Other
            }
            None => panic!("unexpected EOF in JSON"),
        }
    }
}

fn parse_json(raw: &str) -> Json {
    JsonParser {
        bytes: raw.as_bytes(),
        pos: 0,
    }
    .parse_val()
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create OUT_DIR asset directory");
    for entry in fs::read_dir(src).expect("read asset directory") {
        let entry = entry.expect("read asset entry");
        let file_type = entry.file_type().expect("stat asset entry");
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).expect("copy asset into OUT_DIR");
        }
    }
}

fn copy_file(src: &Path, dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).expect("create OUT_DIR asset parent");
    }
    fs::copy(src, dst).expect("copy asset file into OUT_DIR");
}

fn record_design_graph_ops(
    graph_json: &Json,
    seen_ops: &mut BTreeSet<String>,
    design_ops: &mut Vec<String>,
    op_versions: &mut BTreeMap<String, String>,
) {
    let nodes = graph_json
        .get("nodes")
        .and_then(Json::as_arr)
        .expect("design graph must contain nodes array");
    for node in nodes {
        let op = node
            .get("operator")
            .and_then(Json::as_str)
            .expect("node must contain operator string");
        let ver = node
            .get("operator_version")
            .and_then(Json::as_str)
            .unwrap_or("1");
        if let Some(prev) = op_versions.insert(op.to_owned(), ver.to_owned()) {
            assert_eq!(prev, ver, "conflicting operator_version for {op}");
        }
        if seen_ops.insert(op.to_owned()) {
            design_ops.push(op.to_owned());
        }
    }
}

fn format_str_array(name: &str, items: &[String]) -> String {
    let mut out = format!(
        "pub(super) const {name}: [&'static str; {}] = [\n",
        items.len()
    );
    for item in items {
        out.push_str(&format!("    {item:?},\n"));
    }
    out.push_str("];\n\n");
    out
}

fn render_embedded_dagpipe(
    paths: &[String],
    design_ops: &[String],
    design_ids: &[String],
    op_versions: &BTreeMap<String, String>,
) -> String {
    let mut code = format!(
        "pub(super) const EMBEDDED_GRAPH_PATHS: [(&'static str, &'static str); {}] = [\n",
        paths.len()
    );
    for path in paths {
        let inc = format!("/assets/{path}");
        code.push_str(&format!(
            "    ({path:?}, include_str!(concat!(env!(\"OUT_DIR\"), {inc:?}))),\n"
        ));
    }
    code.push_str("];\n\n");
    code.push_str(&format_str_array("DESIGN_GRAPH_OPERATOR_NAMES", design_ops));
    code.push_str(&format_str_array("DESIGN_GRAPH_IDS", design_ids));
    code.push_str(
        "pub(super) fn design_graph_operator_version(name: &str) -> &'static str {\n    match name {\n",
    );
    for (op, ver) in op_versions {
        if ver != "1" {
            code.push_str(&format!("        {op:?} => {ver:?},\n"));
        }
    }
    code.push_str("        _ => \"1\",\n    }\n}\n");
    code
}

fn generate_embedded_dagpipe(out_assets: &Path, out_dir: &Path) {
    let manifest_raw =
        fs::read_to_string(out_assets.join("docs/dagpipe/manifest.json")).expect("read manifest");
    let manifest = parse_json(&manifest_raw);
    let entries = manifest
        .get("graphs")
        .and_then(Json::as_arr)
        .expect("manifest must contain graphs array");
    let (mut paths, mut design_ids, mut design_ops) = (Vec::new(), Vec::new(), Vec::new());
    let (mut seen_ops, mut op_versions) = (BTreeSet::new(), BTreeMap::new());
    for entry in entries {
        let id = entry.get("id").and_then(Json::as_str).expect("graph id");
        let path = entry
            .get("path")
            .and_then(Json::as_str)
            .expect("graph path");
        paths.push(path.to_owned());
        if !path.starts_with("contracts/") {
            let graph_raw = fs::read_to_string(out_assets.join(path)).expect("read design graph");
            record_design_graph_ops(
                &parse_json(&graph_raw),
                &mut seen_ops,
                &mut design_ops,
                &mut op_versions,
            );
            design_ids.push(id.to_owned());
        }
    }
    let code = render_embedded_dagpipe(&paths, &design_ops, &design_ids, &op_versions);
    fs::write(out_dir.join("embedded_dagpipe.rs"), code).expect("write embedded_dagpipe.rs");
}

fn emit_version(manifest_dir: &Path) {
    let mut version = String::new();
    File::open(manifest_dir.join("release-version"))
        .and_then(|mut file| file.read_to_string(&mut version))
        .expect("read rust/release-version");
    let version = version.trim();
    assert!(
        version.split('.').count() == 3
            && version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            && version.split('.').nth(2).unwrap_or("").len() == 4,
        "release-version must be semver-style with a four-digit patch: {version}"
    );
    println!("cargo:rustc-env=APPSDK_VERSION={version}");
    println!("cargo:rerun-if-changed=release-version");
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    emit_version(&manifest_dir);
    let bundled_root = manifest_dir.join("assets");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let out_assets = out_dir.join("assets");
    let workspace_root = manifest_dir
        .parent()
        .filter(|root| root.join("docs/dagpipe/manifest.json").is_file());
    let src_root = workspace_root.unwrap_or(&bundled_root);
    let single_files = [
        "templates/minimal/AGENTS.md",
        "templates/minimal/src/skeleton/README.md",
        "templates/minimal/src/operators/README.md",
        "templates/minimal/src/config/README.md",
        "memory/index.md",
        "contracts/dagpipe/fix-lifecycle.graph.json",
        "contracts/dagpipe/notification.graph.json",
        "contracts/project.schema.json",
        "docs/dagpipe/manifest.json",
    ];
    for rel in single_files {
        let src = src_root.join(rel);
        let chosen = if src.is_file() {
            src
        } else {
            bundled_root.join(rel)
        };
        println!("cargo:rerun-if-changed={}", chosen.display());
        copy_file(&chosen, &out_assets.join(rel));
    }
    let docs_dagpipe = if src_root.join("docs/dagpipe").is_dir() {
        src_root.join("docs/dagpipe")
    } else {
        bundled_root.join("docs/dagpipe")
    };
    println!("cargo:rerun-if-changed={}", docs_dagpipe.display());
    copy_dir_recursive(&docs_dagpipe, &out_assets.join("docs/dagpipe"));
    generate_embedded_dagpipe(&out_assets, &out_dir);
}
