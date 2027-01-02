//! AppSDK's own command domains. Store names describe authority, not copies.
use pipeline_runtime::ontology::{BoundRelation, ObjectRule, Ontology, RelationRule};
use serde::Serialize;
use std::sync::OnceLock;

// @table:objects module=appsdk
pub(crate) const OBJECTS: &[ObjectRule] = &[
    ObjectRule::new("Project", "project_id", ".appsdk/project.json", "verify", "project", false),
    ObjectRule::new("Requirement", "requirement_id", ".appsdk/requirements.json", "requirements show", "requirements", true),
    ObjectRule::new("Distribution", "version", "rust/release-version", "version", "build", false),
    ObjectRule::new("Memory", "id", "memory/", "index", "project-memory", true),
    ObjectRule::new("Graph", "id", "DAGPipe", "dagpipe inspect", "dagpipe", false),
    ObjectRule::new("VerificationSkill", "skill_path", ".agents/skills/verify-*", "verify", "verify", false),
    ObjectRule::new("ReuseGate", "fingerprint", ".appsdk/reuse-baseline.json", "verify", "verify", false),
    ObjectRule::new("BloatGate", "project_id", ".appsdk/shell-manifest.json", "verify", "verify", false),
    ObjectRule::new("Catalog", "query", "live", "catalog search", "catalog", true),
    ObjectRule::new("Netlist", "project_id", ".appsdk/chip-netlist.json", "netlist audit", "netlist", true),
    ObjectRule::new("Gate", "project_id", ".appsdk/chip-change-gate.json", "gate check", "gate", true),
    ObjectRule::new("Table", "root", ".tables/", "table check-standard", "table", true),
    ObjectRule::new("Worktree", "slug", "/Volumes/extension/playground", "wt check-limit", "wt", true),
    ObjectRule::new("Ci", "scope", "live", "ci verify-scope", "ci", true),
    ObjectRule::new("Seal", "chip_id", "chips/sealed/", "seal verify", "seal", true),
    ObjectRule::new("Install", "prefix", "~/.local/bin", "install-assets", "install", false),
];

const fn rel(
    from: &'static str,
    relation: &'static str,
    to: &'static str,
    cardinality: &'static str,
    direction: &'static str,
) -> RelationRule {
    RelationRule {
        from,
        relation,
        to,
        cardinality,
        direction,
    }
}

// @table:relations module=appsdk
pub(crate) const RELATIONS: &[RelationRule] = &[
    rel("Project", "owns", "Requirement", "0..*", "downward"),
    rel("Distribution", "exposes", "Graph", "1..*", "forward"),
    rel("Distribution", "bootstraps", "Project", "0..*", "forward"),
    rel("Distribution", "verifies", "Project", "0..*", "forward"),
    rel("Distribution", "seals", "Seal", "0..*", "forward"),
    rel("Distribution", "installs", "Install", "1..*", "forward"),
    rel("Project", "records", "Memory", "0..*", "forward"),
    rel("Project", "verifies_with", "VerificationSkill", "0..1", "forward"),
    rel("Project", "guards_reuse", "ReuseGate", "0..1", "forward"),
    rel("Project", "guards_bloat", "BloatGate", "0..1", "forward"),
    rel("Project", "indexes", "Catalog", "0..1", "forward"),
    rel("Project", "audits_netlist", "Netlist", "0..1", "forward"),
    rel("Project", "enforces_gate", "Gate", "0..1", "forward"),
    rel("Project", "governs_tables", "Table", "0..*", "forward"),
    rel("Project", "isolates_worktree", "Worktree", "0..20", "forward"),
    rel("Project", "verifies_ci", "Ci", "0..*", "forward"),
];

#[derive(Serialize)]
pub(crate) struct ChipRule {
    pub chip_id: &'static str,
    pub tier: &'static str,
    pub cold_policy: &'static str,
    pub in_port: &'static str,
    pub out_port: &'static str,
    pub effect: &'static str,
    pub owner: &'static str,
    pub sealed_ref: &'static str,
}

const fn chip(
    chip_id: &'static str,
    cold_policy: &'static str,
    in_port: &'static str,
    out_port: &'static str,
    effect: &'static str,
    owner: &'static str,
) -> ChipRule {
    ChipRule {
        chip_id,
        tier: "L2",
        cold_policy,
        in_port,
        out_port,
        effect,
        owner,
        sealed_ref: "",
    }
}

// @table:chips module=appsdk
pub(crate) const CHIPS: &[ChipRule] = &[
    chip("appsdk.dispatch", "DispatchPolicy", "argv", "result", "External", "skeleton"),
    chip("init", "Init", "request", "receipt", "Write", "init"),
    chip("verify", "PathBuf", "request", "receipt", "Read", "verify"),
    chip("requirements.apply", "ApplyContext", "input", "receipt", "Write", "requirements"),
    chip("memory", "Rules", "request", "receipt", "External", "memory"),
    chip("memory.commit", "Scope", "changes", "receipt", "Write", "memory"),
];

pub(crate) fn model() -> Result<&'static Ontology<'static>, &'static str> {
    static MODEL: OnceLock<Result<Ontology<'static>, &'static str>> = OnceLock::new();
    MODEL
        .get_or_init(|| Ontology::load(OBJECTS, RELATIONS))
        .as_ref()
        .map_err(|error| *error)
}

pub(crate) fn bound_relation(
    from: &'static str,
    relation: &'static str,
    to: &'static str,
    direction: &'static str,
) -> Result<BoundRelation<'static>, &'static str> {
    model()?.relation(from, relation, to)?.bind(direction)
}

pub(crate) fn resolve_domain_action<F: Copy>(
    from: &'static str,
    relation: &'static str,
    object: &'static str,
    rows: &[(&'static str, F)],
    sub: &str,
) -> Result<Option<F>, &'static str> {
    let m = model()?;
    m.relation(from, relation, object)?.bind("forward")?;
    Ok(m.actions(object, rows)?.get(sub))
}
