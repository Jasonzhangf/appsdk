//! Version 1 JSON binding. Matching and authorization stay in the library.
use crate::find_rule;
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use std::collections::BTreeMap;

#[derive(PartialEq)]
enum Scalar {
    Text(String),
    Literal(String),
}
type Fields = BTreeMap<String, Scalar>;

// Never silently replace a condition with a later value of the same key.
fn fields<'de, D: Deserializer<'de>>(d: D) -> Result<Fields, D::Error> {
    struct Unique;
    impl<'de> serde::de::Visitor<'de> for Unique {
        type Value = Fields;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an object with unique scalar facts")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut input: A) -> Result<Fields, A::Error> {
            use serde::de::Error;
            let mut values = Fields::new();
            while let Some((key, raw)) = input.next_entry::<String, &RawValue>()? {
                let value = match raw.get().as_bytes()[0] {
                    b'[' | b'{' => return Err(A::Error::custom("expected scalar")),
                    b'"' => {
                        Scalar::Text(serde_json::from_str(raw.get()).map_err(A::Error::custom)?)
                    }
                    _ => Scalar::Literal(raw.get().to_owned()),
                };
                if key.is_empty() || values.insert(key, value).is_some() {
                    return Err(A::Error::custom("invalid or duplicate fact"));
                }
            }
            Ok(values)
        }
    }
    d.deserialize_map(Unique)
}

#[derive(Clone, Copy, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Unique,
    Ordered,
    All,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    #[serde(default)]
    mode: Mode,
    #[serde(deserialize_with = "fields")]
    facts: Fields,
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    #[serde(deserialize_with = "fields")]
    when: Fields,
    #[serde(default, deserialize_with = "fields")]
    require: Fields,
    plan: Box<RawValue>,
}

/// One decision for native and JSON consumers. Projection must be pure.
/// All selected rows must pass before the caller receives any plans.
pub fn decide<Row, Plan>(
    rules: &[Row],
    mode: Mode,
    matches: impl Fn(&Row) -> bool,
    project: impl Fn(&Row) -> Result<Plan, &'static str>,
) -> Result<Vec<Plan>, &'static str> {
    let selected = match mode {
        Mode::Unique => find_rule(rules, matches)?,
        Mode::Ordered => crate::ordered(rules, matches),
        Mode::All => {
            let plans = crate::matching(rules, matches)
                .map(project)
                .collect::<Result<Vec<_>, _>>()?;
            if plans.is_empty() {
                return Err("TABLE_NO_MATCH");
            }
            return Ok(plans);
        }
    };
    Ok(vec![project(selected.ok_or("TABLE_NO_MATCH")?)?])
}

/// Resolve a complete JSON decision before returning any plan. Missing and null differ.
pub fn decide_json(input: &str) -> Result<String, &'static str> {
    let Request { mode, facts, rules } =
        serde_json::from_str(input).map_err(|_| "TABLE_INVALID_REQUEST")?;
    let holds = |conditions: &Fields| conditions.iter().all(|(k, v)| facts.get(k) == Some(v));
    let matches = |rule: &Rule| holds(&rule.when);
    let plan = |rule: &Rule| {
        if !holds(&rule.require) {
            return Err("TABLE_GUARD_DENIED");
        }
        Ok(rule.plan.get().to_owned())
    };
    let mut plans = decide(&rules, mode, matches, plan)?;
    match mode {
        Mode::All => Ok(format!("[{}]", plans.join(","))),
        Mode::Unique | Mode::Ordered => plans.pop().ok_or("TABLE_NO_MATCH"),
    }
}
