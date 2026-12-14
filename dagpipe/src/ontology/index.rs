use super::{gate, ObjectRule, RelationRule, TransitionRule};
use std::{collections::BTreeMap, ops::RangeInclusive};

type EdgeKey<'a> = (&'a str, &'a str, &'a str);
type Error = &'static str;

/// Materialize only complete-table decisions. No rule selection on the hot path.
pub(crate) fn compile<'a, R, K: Ord, V>(
    rows: &'a [R],
    key: impl Fn(&R) -> K,
    bind: impl Fn(&'a R) -> Result<V, Error>,
) -> Result<BTreeMap<K, V>, Error> {
    // Partition all declarations by their complete identity. Preserve every
    // duplicate for the shared engine. Never scan the whole table per key.
    let mut keyed: Vec<_> = rows.iter().map(|row| (key(row), row)).collect();
    keyed.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    keyed
        .chunk_by(|a, b| a.0 == b.0)
        .map(|bucket| {
            let (_, found) =
                table_engine::find_rule(bucket, |_| true)?.ok_or("ONTOLOGY_RULE_MISSING")?;
            Ok((key(found), bind(found)?))
        })
        .collect()
}

pub struct Ontology<'a> {
    objects: BTreeMap<&'static str, &'a ObjectRule>,
    relations: BTreeMap<EdgeKey<'static>, Relation<'a>>,
}

pub struct Relation<'a> {
    pub from: &'a ObjectRule,
    pub to: &'a ObjectRule,
    pub rule: &'a RelationRule,
    bounds: RangeInclusive<usize>,
}

/// Direction has already been checked. The data owner supplies the actual
/// post-operation population once it holds its write lock.
#[derive(Clone, Copy)]
pub struct BoundRelation<'a>(&'a RangeInclusive<usize>);
impl BoundRelation<'_> {
    /// Avoid a store scan for unrestricted 0..* relations.
    pub fn needs_count(&self) -> bool {
        *self.0.start() != 0 || *self.0.end() != usize::MAX
    }
    pub fn check_count(&self, count: usize) -> Result<(), Error> {
        gate::require(self.0.contains(&count), "ONTOLOGY_CARDINALITY_MISMATCH")
    }
}

impl Relation<'_> {
    /// Direction labels belong to the declaring domain. Count is per source.
    pub fn check(&self, direction: &str, count: usize) -> Result<(), Error> {
        self.bind(direction)?.check_count(count)
    }
    pub fn bind(&self, direction: &str) -> Result<BoundRelation<'_>, Error> {
        gate::require(
            direction == self.rule.direction,
            "ONTOLOGY_DIRECTION_MISMATCH",
        )?;
        Ok(BoundRelation(&self.bounds))
    }
}

pub(super) fn cardinality(value: &str) -> Result<RangeInclusive<usize>, Error> {
    const INVALID: Error = "ONTOLOGY_INVALID_CARDINALITY";
    let (min, max) = value.split_once("..").ok_or(INVALID)?;
    let min = min.parse::<usize>().map_err(|_| INVALID)?;
    let max = if max == "*" {
        usize::MAX
    } else {
        max.parse::<usize>().map_err(|_| INVALID)?
    };
    gate::require(min <= max, INVALID)?;
    Ok(min..=max)
}

impl<'a> Ontology<'a> {
    /// Bind directed triples with inclusive N..M or N..* bounds.
    pub fn load(objects: &'a [ObjectRule], relations: &'a [RelationRule]) -> Result<Self, Error> {
        let objects = compile(
            objects,
            |o| o.object,
            |o| {
                gate::require(o.valid(), "ONTOLOGY_INVALID_OBJECT")?;
                Ok(o)
            },
        )?;
        let endpoint = |name: &str| objects.get(name).copied().ok_or("ONTOLOGY_OBJECT_MISSING");
        let relations = compile(
            relations,
            |r| (r.from, r.relation, r.to),
            |rule| {
                gate::require(
                    !rule.relation.trim().is_empty() && !rule.direction.trim().is_empty(),
                    "ONTOLOGY_INVALID_RELATION",
                )?;
                Ok(Relation {
                    from: endpoint(rule.from)?,
                    to: endpoint(rule.to)?,
                    rule,
                    bounds: cardinality(rule.cardinality)?,
                })
            },
        )?;
        Ok(Self { objects, relations })
    }

    pub fn object(&self, name: &str) -> Result<&'a ObjectRule, Error> {
        self.objects
            .get(name)
            .copied()
            .ok_or("ONTOLOGY_OBJECT_MISSING")
    }

    pub fn relation<'b>(
        &'b self,
        from: &'b str,
        name: &'b str,
        to: &'b str,
    ) -> Result<&'b Relation<'a>, Error> {
        self.relations
            .get(&(from, name, to))
            .ok_or("ONTOLOGY_RELATION_MISSING")
    }

    /// Each key selects a native action directly. This also handles borrowed
    /// input types and domain-specific errors without converting to JSON.
    pub fn actions<K: Copy + Ord, F: Copy>(
        &self,
        name: &str,
        rows: &[(K, F)],
    ) -> Result<Actions<K, F>, Error> {
        gate::require(self.object(name)?.stateful, "ONTOLOGY_STATELESS_OBJECT")?;
        gate::require(!rows.is_empty(), "ONTOLOGY_ACTIONS_EMPTY")?;
        Ok(Actions(compile(rows, |r| r.0, |r| Ok(r.1))?))
    }

    /// Bind once per stateful type so each domain can use native enums and facts.
    pub fn transitions<'r, S: Copy + Ord, A: Copy + Ord, F>(
        &self,
        name: &str,
        rows: &'r [TransitionRule<S, A, F>],
    ) -> Result<Transitions<'r, S, A, F>, Error> {
        gate::require(self.object(name)?.stateful, "ONTOLOGY_STATELESS_OBJECT")?;
        Ok(Transitions {
            edges: compile(rows, |r| (r.from, r.op), Ok)?,
        })
    }
}

pub struct Actions<K, F>(BTreeMap<K, F>);
impl<K: Ord, F: Copy> Actions<K, F> {
    pub fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<F>
    where
        K: std::borrow::Borrow<Q>,
    {
        self.0.get(key).copied()
    }
    pub fn resolve(&self, key: &K) -> Result<F, Error> {
        self.get(key).ok_or("ONTOLOGY_ACTION_MISSING")
    }
}

pub struct Transitions<'r, S, A, F> {
    edges: BTreeMap<(S, A), &'r TransitionRule<S, A, F>>,
}

impl<S: Copy + Ord, A: Ord, F> Transitions<'_, S, A, F> {
    /// Only the guard depends on current facts. The engine already resolved
    /// the unique edge at load time, including its destination.
    pub fn transition(&self, state: S, action: A, facts: &F) -> Result<S, Error> {
        let edge = self
            .edges
            .get(&(state, action))
            .ok_or("ONTOLOGY_TRANSITION_MISSING")?;
        (edge.guard)(facts)?;
        Ok(edge.to)
    }
}
