// @chip:circuit-pure
use crate::operators::facts::policy::{any_rule_matches, decide_flag_pla_n};
use pipeline_runtime::operators::{
    flag_lut::{FlagRow, ANY, IS, NOT},
    lut, mux,
};

// @table:config id=table.section_schemas object=TableSchema module=table
pub(crate) const SECTION_SCHEMAS: &[(&str, &str, &[&str])] = &[
    (
        "objects",
        "Objects",
        &[
            "Object",
            "IdField",
            "AuthorityStore",
            "DerivedViews",
            "Owner",
            "Stateful",
        ],
    ),
    (
        "relations",
        "Relations",
        &[
            "From",
            "Relation",
            "To",
            "Cardinality",
            "Direction",
            "Cascade",
        ],
    ),
    (
        "transitions",
        "Transitions",
        &["Object", "From", "Op", "Guard", "To", "Emit", "Source"],
    ),
    (
        "decisions",
        "Decisions",
        &["Object", "State", "Fact", "Op", "Escalation", "Source"],
    ),
    (
        "protocols",
        "Protocols",
        &[
            "Direction",
            "Protocol",
            "WireKey",
            "Canonical",
            "TargetOp",
            "Source",
        ],
    ),
    (
        "events",
        "Events",
        &[
            "Event",
            "Mode",
            "Producer",
            "Consumer",
            "TargetOp",
            "Coalesce",
            "OnFailure",
            "Source",
        ],
    ),
    (
        "permissions",
        "Permissions",
        &["Actor", "Channel", "Target", "Effect", "Guard", "Source"],
    ),
    (
        "resources",
        "Resources",
        &[
            "Resource",
            "Owner",
            "ConcurrencyRule",
            "AcquireAt",
            "ReleaseAt",
            "Recovery",
            "Source",
        ],
    ),
    (
        "config",
        "Config",
        &[
            "Key",
            "Type",
            "SourcePriority",
            "Default",
            "HotReload",
            "Sensitive",
            "Source",
        ],
    ),
    (
        "chips",
        "Chips",
        &[
            "ChipId",
            "Tier",
            "ColdPolicy",
            "InPort",
            "OutPort",
            "Effect",
            "Owner",
            "SealedRef",
            "Source",
        ],
    ),
];

// @table:protocols id=table.kind_aliases object=TableTag module=table
pub(crate) const TAG_KIND_ALIASES: &[(&str, &str)] = &[
    ("object", "objects"),
    ("relation", "relations"),
    ("transition", "transitions"),
    ("fsm", "transitions"),
    ("decision", "decisions"),
    ("policy", "decisions"),
    ("protocol", "protocols"),
    ("route", "protocols"),
    ("routes", "protocols"),
    ("ui", "protocols"),
    ("event", "events"),
    ("permission", "permissions"),
    ("resource", "resources"),
    ("chip", "chips"),
];

// @table:config id=table.canonical_kinds object=TableTag module=table
pub(crate) const CANONICAL_KINDS: &[&str] = &[
    "objects",
    "relations",
    "transitions",
    "decisions",
    "protocols",
    "events",
    "permissions",
    "resources",
    "config",
    "chips",
];

// @table:config id=table.rust_row_types object=TableStandard module=table
// (name, is_standard, is_fsm, is_fsm_suffix)
pub(crate) const RUST_ROW_TYPES: &[(&str, bool, bool, bool)] = &[
    ("AliasRow", true, false, false),
    ("PrefixRouteRow", true, false, false),
    ("FlagRow", true, false, false),
    ("ObjectRule", true, false, false),
    ("RelationRule", true, false, false),
    ("TransitionRule", true, true, true),
    ("TransitionRow", true, true, true),
    ("EnabledOpRow", true, true, true),
    ("EnabledOpRule", false, false, true),
    ("RangeBucketRow", true, false, false),
    ("RetryBackoffRow", true, false, false),
];

// @table:config id=table.scalar_key_types object=TableStandard module=table
pub(crate) const SCALAR_KEY_TYPES: &[&str] = &[
    "str", "String", "u8", "u16", "u32", "u64", "u128", "i8", "i16", "i32", "i64", "usize",
    "isize", "char", "bool",
];

// @table:config id=table.confidence_map object=TableStatus module=table
pub(crate) const CONFIDENCE_TABLE: &[(&str, &str)] = &[
    ("FRESH", "HIGH"),
    ("EXTRACTED", "HIGH"),
    ("STALE", "LOW"),
    ("UNSTAMPED", "LOW"),
    ("BROKEN_PATHS", "ZERO"),
    ("MISSING", "ZERO"),
];

// @table:config id=table.code_exts object=TableScanner module=table
pub(crate) const CODE_EXTS: &[&str] = &[
    "rs", "ts", "tsx", "js", "mjs", "cjs", "py", "go", "java", "kt", "swift", "cs", "c", "cc",
    "cpp", "h", "hpp", "rb",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagKindClass {
    Canonical(&'static str),
    DeprecatedAlias(&'static str),
    Unknown,
}

// Exhaustive decision table over [strict, ok] -> exit code.
// @table:decisions id=table.strict_exit hit=unique object=TableStandard module=table
pub(crate) const STRICT_EXIT_DECISIONS: &[FlagRow<i32, 2>] = &[
    FlagRow {
        when: [IS, NOT],
        out: 1,
    },
    FlagRow {
        when: [IS, IS],
        out: 0,
    },
    FlagRow {
        when: [NOT, ANY],
        out: 0,
    },
];

pub(crate) fn decide_strict_exit(strict: bool, ok: bool) -> i32 {
    decide_flag_pla_n(STRICT_EXIT_DECISIONS, [strict, ok], 1)
}

pub(crate) fn classify_tag_kind(raw_kind: &str) -> TagKindClass {
    let canon = lut::lookup_value(
        &[
            ("objects", "objects"),
            ("relations", "relations"),
            ("transitions", "transitions"),
            ("decisions", "decisions"),
            ("protocols", "protocols"),
            ("events", "events"),
            ("permissions", "permissions"),
            ("resources", "resources"),
            ("config", "config"),
            ("chips", "chips"),
        ],
        &raw_kind,
    )
    .ok()
    .flatten();
    let alias = lut::lookup_value(TAG_KIND_ALIASES, &raw_kind)
        .ok()
        .flatten();
    mux::mux_opt_lazy(canon, TagKindClass::Canonical, || {
        mux::mux_opt(
            alias.map(TagKindClass::DeprecatedAlias),
            TagKindClass::Unknown,
        )
    })
}

pub(crate) fn is_standard_row_type(name: &str) -> bool {
    table_engine::find_rule(RUST_ROW_TYPES, |(n, is_std, _, _)| *is_std && *n == name)
        .ok()
        .flatten()
        .is_some()
}

pub(crate) fn is_fsm_row_type(name: &str) -> bool {
    table_engine::find_rule(RUST_ROW_TYPES, |(n, _, is_fsm, _)| *is_fsm && *n == name)
        .ok()
        .flatten()
        .is_some()
}

pub(crate) fn has_fsm_row_suffix(name: &str) -> bool {
    any_rule_matches(RUST_ROW_TYPES, |(n, _, _, is_suffix)| {
        *is_suffix && name.ends_with(n)
    })
}

pub(crate) fn confidence_for_status(status: &str) -> &'static str {
    lut::lookup_value(CONFIDENCE_TABLE, &status)
        .ok()
        .flatten()
        .unwrap_or("ZERO")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_canonical_alias_and_unknown_kinds() {
        assert_eq!(
            classify_tag_kind("decisions"),
            TagKindClass::Canonical("decisions")
        );
        assert_eq!(
            classify_tag_kind("fsm"),
            TagKindClass::DeprecatedAlias("transitions")
        );
        assert_eq!(
            classify_tag_kind("policy"),
            TagKindClass::DeprecatedAlias("decisions")
        );
        assert_eq!(classify_tag_kind("bogus"), TagKindClass::Unknown);
    }

    #[test]
    fn strict_exit_truth_table() {
        assert_eq!(decide_strict_exit(true, false), 1);
        assert_eq!(decide_strict_exit(true, true), 0);
        assert_eq!(decide_strict_exit(false, false), 0);
        assert_eq!(decide_strict_exit(false, true), 0);
    }
}
