//! A typed operation table. Route metadata and the function pointer are one
//! declaration. No dispatcher can receive a plan it must interpret again.
use serde::Serialize;

/// Consume exactly one command token, preserving absent vs empty and the
/// untouched tail. The caller owns usage, aliases and missing-key policy.
pub fn bind_command<A: Iterator<Item = String>, T>(
    mut args: A,
    lookup: impl FnOnce(&str) -> Option<T>,
) -> (Option<String>, Option<T>, A) {
    let name = args.next();
    let binding = name.as_deref().and_then(lookup);
    (name, binding, args)
}

#[derive(Serialize)]
pub struct Operation<I, O> {
    pub command: &'static str,
    pub aliases: &'static [&'static str],
    pub object: &'static str,
    /// Source, relation and direction required to bind this object.
    pub via: Option<(&'static str, &'static str, &'static str)>,
    pub delegate_help: bool,
    pub usage: &'static str,
    #[serde(skip)]
    chip: fn(I) -> O,
}

pub struct BoundOperation<'a, I, O>(&'a Operation<I, O>);
impl<I, O> Copy for BoundOperation<'_, I, O> {}
impl<I, O> Clone for BoundOperation<'_, I, O> {
    fn clone(&self) -> Self {
        *self
    }
}
/// Validate every operation before exposing any alias or executable.
pub struct Catalog<'a, I, O>(std::collections::BTreeMap<&'static str, BoundOperation<'a, I, O>>);
impl<'a, I, O> Catalog<'a, I, O> {
    pub fn bind(
        rows: &'a [Operation<I, O>],
        model: &crate::ontology::Ontology<'_>,
    ) -> Result<Self, &'static str> {
        let mut keys = Vec::with_capacity(rows.len());
        for row in rows {
            let bound = row.bind(model)?;
            for key in std::iter::once(row.command).chain(row.aliases.iter().copied()) {
                if key.is_empty() {
                    return Err("EMPTY_COMMAND");
                }
                keys.push((key, bound));
            }
        }
        crate::ontology::compile_index(&keys, |r| r.0, |r| Ok(r.1)).map(Self)
    }
    pub fn resolve(&self, key: &str) -> Option<BoundOperation<'a, I, O>> {
        self.0.get(key).copied()
    }
}
impl<I, O> BoundOperation<'_, I, O> {
    pub fn usage(&self) -> &'static str {
        self.0.usage
    }
    pub fn delegates_help(&self) -> bool {
        self.0.delegate_help
    }
    pub fn command(&self) -> &'static str {
        self.0.command
    }
    pub fn invoke(self, input: I) -> O {
        (self.0.chip)(input)
    }
}
impl<I, O> Operation<I, O> {
    pub const fn new(
        command: &'static str,
        aliases: &'static [&'static str],
        object: &'static str,
        via: Option<(&'static str, &'static str, &'static str)>,
        usage: &'static str,
        chip: fn(I) -> O,
    ) -> Self {
        Self {
            command,
            aliases,
            object,
            via,
            usage,
            chip,
            delegate_help: false,
        }
    }
    pub const fn with_delegated_help(mut self) -> Self {
        self.delegate_help = true;
        self
    }
    pub fn bind(
        &self,
        model: &crate::ontology::Ontology<'_>,
    ) -> Result<BoundOperation<'_, I, O>, &'static str> {
        match self.via {
            Some((source, relation, direction)) => model
                .relation(source, relation, self.object)?
                .bind(direction)
                .map(|_| ()),
            None => model.object(self.object).map(|_| ()),
        }?;
        Ok(BoundOperation(self))
    }
}

const fn const_str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

const fn op_key<I, O>(row: &Operation<I, O>, i: usize) -> &'static str {
    if i == 0 {
        row.command
    } else {
        row.aliases[i - 1]
    }
}

const fn assert_unique_in_row<I, O>(name: &str, row: &Operation<I, O>, limit: usize) {
    let mut b = 0;
    while b < limit {
        assert!(!const_str_eq(name, op_key(row, b)), "ambiguous command");
        b += 1;
    }
}

const fn assert_unique_before<I, O>(rows: &[Operation<I, O>], name: &str, i: usize, a: usize) {
    let mut j = 0;
    while j <= i {
        let limit = if j < i { rows[j].aliases.len() + 1 } else { a };
        assert_unique_in_row(name, &rows[j], limit);
        j += 1;
    }
}

const fn assert_row_keys_unique<I, O>(rows: &[Operation<I, O>], i: usize) {
    let mut a = 0;
    while a <= rows[i].aliases.len() {
        let name = op_key(&rows[i], a);
        assert!(!name.is_empty(), "empty command");
        assert_unique_before(rows, name, i, a);
        a += 1;
    }
}

/// For fixed tables, reject ambiguous names during Rust constant evaluation.
/// The function pointer ABI is checked by the Rust compiler.
pub const fn checked<I, O>(rows: &'static [Operation<I, O>]) -> &'static [Operation<I, O>] {
    let mut i = 0;
    while i < rows.len() {
        assert!(
            !rows[i].object.is_empty() && !rows[i].usage.is_empty(),
            "missing semantic binding"
        );
        assert_row_keys_unique(rows, i);
        i += 1;
    }
    rows
}

pub fn resolve<'a, I, O>(
    rows: &'a [Operation<I, O>],
    key: &str,
) -> Result<Option<&'a Operation<I, O>>, &'static str> {
    table_engine::find_rule(rows, |row| row.command == key || row.aliases.contains(&key))
}
