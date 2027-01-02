use super::super::netlist::{build_netlist_dir, NetlistOptions};
use super::git_io::{
    emit_error, git_output_nul_set, git_run_checked, load_receipt, read_bytes_opt,
    run_feature_projection_cmd,
};
use super::policy::{
    decide_feature_base, decide_feature_check, FEATURE_PROJECTION_POLICY, RECEIPT_KIND_FEATURE,
    RECEIPT_SCHEMA,
};
use super::receipts::CheckGateOptions;
use super::receipts_feature_auth::{
    auth_feature, collect_required, err_json, load_verified_reqs, msg_feature_ids, publish_feature,
    ReqMap,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;

const INVOCATION_LOG: &str = ".appsdk-control/command-invocations.jsonl";

struct FeatureInputs {
    tree: String,
    base: String,
    required: ReqMap,
    touched: BTreeSet<String>,
}

fn git_str(root: &Path, args: &[&str]) -> Result<String, String> {
    git_run_checked(root, args).map(|b| String::from_utf8_lossy(&b).trim().to_string())
}

fn ok_json(v: &Value) -> i32 {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
    0
}

fn fail_i32(e: Value) -> i32 {
    emit_error(e, 2)
}

fn req_val(req: &ReqMap) -> Value {
    Value::Object(req.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

fn load_auth(root: &Path, receipt: &Path, inp: &FeatureInputs) -> Result<Value, Value> {
    load_receipt(receipt)
        .map_err(|e| err_json(&e))
        .and_then(|r| auth_feature(root, &r, &inp.tree, &inp.base))
}

fn resolve_base(root: &Path, base_ref: Option<&str>) -> Result<String, Value> {
    let target = base_ref.unwrap_or("refs/remotes/origin/main");
    let spec = format!("{target}^{{commit}}");
    let head = git_str(root, &["rev-parse", "--verify", "--end-of-options", &spec])
        .map_err(|_| json!({ "error": decide_feature_base(base_ref.is_some()), "ref": target }))?;
    git_str(root, &["merge-base", &head, "HEAD"])
        .map_err(|_| json!({ "error": "NO_MERGE_BASE", "ref": target }))
}

fn resolve_touched_coverage(
    root: &Path,
    staged: &BTreeSet<String>,
    required: &ReqMap,
    nl_opt: Option<&Value>,
    extra: &[String],
) -> Result<(BTreeSet<String>, BTreeSet<String>), Value> {
    let owned_nl;
    let nl = match nl_opt {
        Some(v) => v,
        None => {
            let (v, rc) = build_netlist_dir(
                root,
                &NetlistOptions {
                    root: root.to_path_buf(),
                    ..Default::default()
                },
            )
            .map_err(|e| json!({ "error": "NETLIST_GATE_FAILED", "detail": e }))?;
            if rc != 0 {
                return Err(json!({ "error": "NETLIST_GATE_FAILED", "summary": v["summary"] }));
            }
            owned_nl = v;
            &owned_nl
        }
    };
    let idx = nl["file_index"].as_object();
    let touched: BTreeSet<String> = staged
        .iter()
        .filter(|f| idx.is_some_and(|m| m.contains_key(f.as_str())))
        .cloned()
        .collect();
    let covered: BTreeSet<String> = required
        .values()
        .flat_map(|r| r["files"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    let mut uncov: BTreeSet<String> = touched.difference(&covered).cloned().collect();
    uncov.extend(extra.iter().filter(|f| !covered.contains(*f)).cloned());
    if !uncov.is_empty() {
        return Err(json!({
            "error": "UNCOVERED_CHIP_FILES",
            "files": uncov,
            "feature_ids": required.keys().collect::<Vec<_>>(),
        }));
    }
    Ok((touched, covered))
}

fn feature_inputs(
    root: &Path,
    base_ref: Option<&str>,
    nl_opt: Option<&Value>,
    extra: &[String],
) -> Result<FeatureInputs, Value> {
    let base = resolve_base(root, base_ref)?;
    let gf = |e: String| json!({ "error": "GIT_FAILED", "detail": e });
    let tree = git_str(root, &["write-tree"]).map_err(gf)?;
    let staged = git_output_nul_set(
        root,
        &[
            "diff",
            "--no-renames",
            "--name-only",
            "-z",
            &base,
            &tree,
            "--",
        ],
    )
    .map_err(gf)?;
    let dirty = git_output_nul_set(root, &["diff", "--name-only", "-z"]).map_err(gf)?;
    if !dirty.is_disjoint(&staged) || !dirty.iter().all(|p| p == INVOCATION_LOG) {
        return Err(err_json("UNSTAGED_CHANGES"));
    }
    let required = collect_required(&load_verified_reqs(root)?, &staged)?;
    let (touched, covered) = resolve_touched_coverage(root, &staged, &required, nl_opt, extra)?;
    let tracked =
        git_output_nul_set(root, &["ls-tree", "-r", "--name-only", "-z", &tree]).map_err(gf)?;
    if required.is_empty() {
        return Err(err_json("NO_ACTIVE_FEATURE"));
    }
    if !covered.is_subset(&tracked) {
        return Err(err_json("FILES_NOT_STAGED"));
    }
    Ok(FeatureInputs {
        tree,
        base,
        required,
        touched,
    })
}

fn run_proj(
    root: &Path,
    receipt: &Path,
    base_ref: Option<&str>,
    inp: &FeatureInputs,
    data: &mut Value,
    fid: &str,
    cmd: &str,
) -> Result<(), i32> {
    if let Some(m) = data["results"].as_object_mut() {
        m.remove(fid);
    }
    let wf = |e: String| fail_i32(json!({ "error": "RECEIPT_WRITE_FAILED", "detail": e }));
    publish_feature(root, receipt, data).map_err(wf)?;
    let mut res = run_feature_projection_cmd(root, &inp.tree, cmd)
        .map_err(|e| fail_i32(json!({ "error": "FEATURE_PROJECTION_FAILED", "detail": e })))?;
    if res["exit_code"].as_i64() != Some(0) {
        return Err(fail_i32(
            json!({ "error": "FEATURE_ACCEPTANCE_FAILED", "feature_id": fid, "result": res }),
        ));
    }
    let cur = feature_inputs(root, base_ref, None, &[]).map_err(fail_i32)?;
    if cur.tree != inp.tree {
        return Err(fail_i32(err_json("STALE_FEATURE")));
    }
    if cur.base != inp.base {
        return Err(fail_i32(
            json!({ "error": "BASE_MISMATCH", "base": cur.base }),
        ));
    }
    if cur.required != inp.required {
        return Err(fail_i32(err_json("INCOMPLETE_FEATURES")));
    }
    res["projected_tree"] = json!(inp.tree);
    data["results"][fid] = res;
    publish_feature(root, receipt, data).map_err(wf)
}

pub(crate) fn record_feature(
    root: &Path,
    receipt: &Path,
    base_ref: Option<&str>,
    fid: &str,
    rid: &str,
    files: &[String],
) -> i32 {
    let inp = match feature_inputs(root, base_ref, None, &[]) {
        Ok(v) => v,
        Err(e) => return fail_i32(e),
    };
    let row = inp.required.get(fid).cloned().unwrap_or(Value::Null);
    let mut sorted = files.to_vec();
    sorted.sort();
    if row["requirement_id"].as_str() != Some(rid) {
        return fail_i32(err_json("INVALID_BINDING"));
    }
    if row["files"] != json!(sorted) {
        return fail_i32(err_json("FILES_MISMATCH"));
    }
    let mut data = match read_bytes_opt(receipt) {
        Some(_) => match load_auth(root, receipt, &inp) {
            Ok(v) => v,
            Err(e) => return fail_i32(e),
        },
        None => json!({
            "schema": RECEIPT_SCHEMA, "kind": RECEIPT_KIND_FEATURE, "tree": inp.tree,
            "base": inp.base, "projection_policy": FEATURE_PROJECTION_POLICY,
            "features": {}, "results": {},
        }),
    };
    data["features"][fid] = row;
    if let Some(m) = data["results"].as_object_mut() {
        m.clear();
    }
    publish_feature(root, receipt, &data).map_or_else(
        |e| fail_i32(json!({ "error": "RECEIPT_WRITE_FAILED", "detail": e })),
        |()| ok_json(&data),
    )
}

pub(crate) fn verify_feature(
    root: &Path,
    receipt: &Path,
    base_ref: Option<&str>,
    fid: &str,
    cmd: &str,
) -> i32 {
    let inp = match feature_inputs(root, base_ref, None, &[]) {
        Ok(v) => v,
        Err(e) => return fail_i32(e),
    };
    let mut data = match load_auth(root, receipt, &inp) {
        Ok(v) => v,
        Err(e) => return fail_i32(e),
    };
    if data["features"] != req_val(&inp.required) {
        return fail_i32(err_json("INCOMPLETE_FEATURES"));
    }
    if inp
        .required
        .get(fid)
        .and_then(|r| r["acceptance_cmd"].as_str())
        != Some(cmd)
    {
        return fail_i32(err_json("COMMAND_MISMATCH"));
    }
    run_proj(root, receipt, base_ref, &inp, &mut data, fid, cmd)
        .map_or_else(|rc| rc, |()| ok_json(&data))
}

fn check_feature_nl_gates(opts: &CheckGateOptions<'_>, nl: &Value, nl_rc: i32) -> Option<i32> {
    let has = |k: &str| nl[k].as_array().is_some_and(|a| !a.is_empty());
    [
        (nl_rc != 0, "NETLIST_GATE_FAILED"),
        (has("topology_errors"), "NETLIST_TOPOLOGY_ERROR"),
        (
            opts.require_registry && has("registry_errors"),
            "REGISTRY_GATE_FAILED",
        ),
        (
            opts.enforce_reuse && has("reuse_errors"),
            "REUSE_GATE_FAILED",
        ),
        (
            opts.enforce_zero_branch && has("zero_branch_errors"),
            "ZERO_BRANCH_GATE_FAILED",
        ),
    ]
    .into_iter()
    .find(|(bad, _)| *bad)
    .map(|(_, code)| fail_i32(json!({ "error": code, "summary": nl["summary"] })))
}

fn check_feature_payload(
    opts: &CheckGateOptions<'_>,
    rpath: &Path,
    inp: &FeatureInputs,
    data: &mut Value,
) -> i32 {
    let res_ok = data["results"].as_object().is_some_and(|m| {
        m.len() == inp.required.len()
            && inp.required.iter().all(|(k, v)| {
                m.get(k).is_some_and(|x| {
                    x["projected_tree"].as_str() == Some(&inp.tree)
                        && x["exit_code"].as_i64() == Some(0)
                        && x["cmd"].as_str() == v["acceptance_cmd"].as_str()
                })
            })
    });
    let msg_ok = opts.commit_msg.is_none_or(|msg| {
        let ids = msg_feature_ids(msg);
        inp.required.keys().all(|k| ids.contains(k))
    });
    let verdict = decide_feature_check(data["features"] == req_val(&inp.required), res_ok, msg_ok);
    if verdict != "pass" {
        return fail_i32(err_json(verdict));
    }
    if opts.run_live {
        for (fid, row) in &inp.required {
            let cmd = row["acceptance_cmd"].as_str().unwrap_or("");
            if let Err(rc) = run_proj(opts.root, rpath, opts.base, inp, data, fid, cmd) {
                return rc;
            }
        }
    }
    ok_json(&json!({
        "ok": true, "gate": "pass_feature_verified",
        "feature_ids": inp.required.keys().collect::<Vec<_>>(),
        "tree": inp.tree, "base": inp.base, "touched_chip_files": inp.touched,
    }))
}

pub(super) fn try_check_feature(
    opts: &CheckGateOptions<'_>,
    nl: &Value,
    nl_rc: i32,
    touched: &[String],
) -> Option<i32> {
    let rpath = opts.receipt_path.filter(|p| p.is_file())?;
    let r = load_receipt(rpath).ok()?;
    if r["kind"].as_str() != Some(RECEIPT_KIND_FEATURE) {
        return None;
    }
    if let Some(rc) = check_feature_nl_gates(opts, nl, nl_rc) {
        return Some(rc);
    }
    let inp = match feature_inputs(opts.root, opts.base, Some(nl), touched) {
        Ok(v) => v,
        Err(e) => return Some(fail_i32(e)),
    };
    let mut data = match auth_feature(opts.root, &r, &inp.tree, &inp.base) {
        Ok(v) => v,
        Err(e) => return Some(fail_i32(e)),
    };
    Some(check_feature_payload(opts, rpath, &inp, &mut data))
}
