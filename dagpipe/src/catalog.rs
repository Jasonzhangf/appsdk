//! A typed operation table. Route metadata and the function pointer are one
//! declaration. No dispatcher can receive a plan it must interpret again.
use serde::Serialize;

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
    pub chip: fn(I) -> O,
}

impl<I, O> Operation<I, O> {
    pub fn bind(&self, model: &crate::ontology::Ontology<'_>) -> Result<(), &'static str> {
        match self.via {
            Some((source, relation, direction)) => model
                .relation(source, relation, self.object)?
                .check(direction, 1),
            None => model.object(self.object).map(|_| ()),
        }
    }
}

/// For fixed tables, reject ambiguous names during Rust constant evaluation.
/// The function pointer ABI is checked by the Rust compiler.
pub const fn checked<I, O>(rows: &'static [Operation<I, O>]) -> &'static [Operation<I, O>] {
    const fn same(a: &str, b: &str) -> bool {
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
    const fn key<I, O>(row: &Operation<I, O>, i: usize) -> &'static str {
        if i == 0 {
            row.command
        } else {
            row.aliases[i - 1]
        }
    }
    let mut i = 0;
    while i < rows.len() {
        assert!(
            !rows[i].object.is_empty() && !rows[i].usage.is_empty(),
            "missing semantic binding"
        );
        let mut a = 0;
        while a <= rows[i].aliases.len() {
            let name = key(&rows[i], a);
            assert!(!name.is_empty(), "empty command");
            let mut j = 0;
            while j <= i {
                let mut b = 0;
                while b <= rows[j].aliases.len() && (j < i || b < a) {
                    assert!(!same(name, key(&rows[j], b)), "ambiguous command");
                    b += 1;
                }
                j += 1;
            }
            a += 1;
        }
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
