use super::git_io::{
    git_absolute_dir, git_run_checked, load_receipt, random_key_32, read_bytes_opt,
    write_atomic_bytes,
};
use super::policy::{
    decide_feature_applicability, decide_feature_auth, is_valid_feature_id, FEATURE_PREFIX,
    FEATURE_PROJECTION_POLICY, RECEIPT_KIND_FEATURE,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(super) type ReqMap = BTreeMap<String, Value>;

pub(super) fn err_json(code: &str) -> Value {
    json!({ "error": code })
}

fn hmac_tag(data: &Value, key: &[u8]) -> Result<String, String> {
    let msg = serde_json::to_vec(data).map_err(|e| e.to_string())?;
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let (mut ip, mut op) = ([0x36u8; 64], [0x5cu8; 64]);
    for i in 0..64 {
        ip[i] ^= k[i];
        op[i] ^= k[i];
    }
    let inner = Sha256::new().chain_update(ip).chain_update(msg).finalize();
    Ok(Sha256::new()
        .chain_update(op)
        .chain_update(inner)
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

pub(super) fn publish_feature(root: &Path, path: &Path, data: &Value) -> Result<(), String> {
    let key = random_key_32();
    write_atomic_bytes(&git_absolute_dir(root)?.join("appsdk-feature.key"), &key)?;
    let mut out = data.clone();
    out["proof"] = json!(hmac_tag(data, &key)?);
    let body = serde_json::to_string_pretty(&out).map_err(|e| e.to_string())? + "\n";
    write_atomic_bytes(path, body.as_bytes())
}

pub(super) fn auth_feature(
    root: &Path,
    receipt: &Value,
    tree: &str,
    base: &str,
) -> Result<Value, Value> {
    let mut obj = receipt
        .as_object()
        .cloned()
        .ok_or_else(|| err_json("INVALID_FEATURE_PROOF"))?;
    let tag = obj
        .remove("proof")
        .and_then(|v| v.as_str().map(String::from));
    let data = Value::Object(obj);
    let key = git_absolute_dir(root)
        .ok()
        .and_then(|d| read_bytes_opt(&d.join("appsdk-feature.key")));
    let proof_ok = tag.zip(key).is_some_and(|(t, k)| {
        hmac_tag(&data, &k).is_ok_and(|e| {
            t.len() == e.len() && t.bytes().zip(e.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0
        })
    });
    let tp_ok = data["tree"].as_str() == Some(tree)
        && data["projection_policy"].as_u64() == Some(FEATURE_PROJECTION_POLICY);
    let verdict = decide_feature_auth(
        proof_ok,
        tp_ok,
        data["kind"].as_str() == Some(RECEIPT_KIND_FEATURE),
        data["base"].as_str() == Some(base),
    );
    match verdict {
        "pass" => Ok(data),
        "BASE_MISMATCH" => Err(json!({ "error": verdict, "base": base })),
        _ => Err(err_json(verdict)),
    }
}

pub(super) fn load_verified_reqs(root: &Path) -> Result<Vec<Value>, Value> {
    git_run_checked(
        root,
        &[
            "ls-files",
            "--error-unmatch",
            ".appsdk/project.json",
            ".appsdk/requirements.json",
        ],
    )
    .map_err(|e| json!({ "error": "REQUIREMENTS_UNTRACKED", "detail": e }))?;
    let inv = || err_json("REQUIREMENTS_INVALID");
    let cfg = load_receipt(&root.join(".appsdk/project.json")).map_err(|_| inv())?;
    let pid = cfg["project_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(inv)?;
    let ledger = load_receipt(&root.join(".appsdk/requirements.json")).map_err(|_| inv())?;
    let changes = ledger["changes"].as_array().ok_or_else(inv)?;
    let hdr_ok = ledger["schema_version"].as_u64() == Some(1)
        && ledger["project_id"].as_str() == Some(pid)
        && ledger["version"].as_u64() == Some(changes.len() as u64);
    if !hdr_ok {
        return Err(inv());
    }
    let (mut seen, mut latest) = (BTreeSet::new(), BTreeMap::new());
    for (i, ch) in changes.iter().enumerate() {
        let req_id = ch["request"]["request_id"]
            .as_str()
            .filter(|s| !s.is_empty());
        let rid = ch["result"]["requirement_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(inv)?;
        let row_ok = ch["version"].as_u64() == Some(i as u64 + 1)
            && ch["request"]["project_id"].as_str() == Some(pid)
            && req_id.is_some_and(|id| seen.insert(id.to_string()));
        if !row_ok {
            return Err(inv());
        }
        latest.insert(rid.to_string(), ch["result"].clone());
    }
    Ok(latest.into_values().collect())
}

fn is_clean_rel(f: &str) -> bool {
    !f.is_empty()
        && !f.starts_with('/')
        && !f.ends_with('/')
        && !f.contains('\\')
        && !f.contains("//")
        && f.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

pub(super) fn collect_required(reqs: &[Value], staged: &BTreeSet<String>) -> Result<ReqMap, Value> {
    let (mut seen, mut map) = (BTreeSet::new(), BTreeMap::new());
    for req in reqs
        .iter()
        .filter(|r| r["status"].as_str() == Some("active"))
    {
        let rid = req["requirement_id"].as_str().unwrap_or("");
        for line in req["text"]
            .as_str()
            .unwrap_or("")
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with(FEATURE_PREFIX))
        {
            let item: Value = serde_json::from_str(&line[FEATURE_PREFIX.len()..])
                .map_err(|e| json!({ "error": "INVALID_FEATURE_JSON", "detail": e.to_string() }))?;
            let fid = item["feature_id"].as_str().unwrap_or("");
            let cmd = item["acceptance_cmd"].as_str().unwrap_or("");
            let bad = || json!({ "error": format!("INVALID_FEATURE: {fid}") });
            let raw = item["files"].as_array().ok_or_else(bad)?;
            let mut files: Vec<String> = raw
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect();
            let uniq: BTreeSet<&str> = files.iter().map(String::as_str).collect();
            let valid = is_valid_feature_id(fid)
                && seen.insert(fid.to_string())
                && !files.is_empty()
                && files.len() == raw.len()
                && uniq.len() == files.len()
                && !cmd.trim().is_empty()
                && files.iter().all(|f| is_clean_rel(f));
            if !valid {
                return Err(bad());
            }
            files.sort();
            let hits = files.iter().any(|f| staged.contains(f));
            if decide_feature_applicability(true, hits) == "require" {
                map.insert(
                    fid.to_string(),
                    json!({ "requirement_id": rid, "files": files, "acceptance_cmd": cmd }),
                );
            }
        }
    }
    Ok(map)
}

pub(super) fn msg_feature_ids(msg: &str) -> BTreeSet<String> {
    let is_c = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
    let (bytes, mut ids, mut i) = (msg.as_bytes(), BTreeSet::new(), 0);
    while i + 5 < bytes.len() {
        if (i == 0 || !is_c(bytes[i - 1])) && &bytes[i..i + 5] == b"FEAT-" {
            let mut e = i + 5;
            while e < bytes.len() && is_c(bytes[e]) {
                e += 1;
            }
            if e > i + 5 {
                ids.insert(msg[i..e].to_string());
                i = e;
                continue;
            }
        }
        i += 1;
    }
    ids
}
