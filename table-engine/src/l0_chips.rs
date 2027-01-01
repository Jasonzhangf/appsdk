// @chip:circuit-pure
//! Shared `L0` pure chip steps and zero-branch selection/PLA/rule operators
//! reused across RouteCodex V3 `StaticChain` circuits (`fan-in >= 2`).

use crate::{decide_one, ordered};

/// FNV-1a 64-bit pair hash over `(seed, identity_hash)` with zero imperative branches.
pub fn fnv1a_pair_u64(seed: u64, identity_hash: u64) -> u64 {
    identity_hash
        .to_le_bytes()
        .into_iter()
        .fold(0xcbf29ce484222325u64 ^ seed, |acc, byte| {
            (acc ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        })
}

// --- L0 Chip 1: `routecodex.v3.l0.validate_arc_output` -----------------------

/// Typed cold policy contract for output-ARC schema verification steps.
pub trait V3L0ArcOutputGatePolicy<Payload> {
    fn validate_arc_output(&self, payload: &Payload) -> Result<(), String>;
}

/// Shared `L0` chip step (`routecodex.v3.l0.validate_arc_output`) enforcing
/// canonical DAGPipe output-ARC schema contracts across Error02-05 and Error06 circuits.
pub fn l0_validate_arc_output<C, Payload>(cold: &C, payload: Payload) -> Result<Payload, String>
where
    C: V3L0ArcOutputGatePolicy<Payload>,
{
    cold.validate_arc_output(&payload)?;
    Ok(payload)
}

// --- L0 Chip 2: `routecodex.v3.l0.match_ordered_rule` ------------------------

/// Stack-resident (`<= 128B`) intermediate wire carrying hot input and matched cold rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V3L0MatchedRulePort<Hot, Rule: 'static> {
    pub hot: Hot,
    pub rule: &'static Rule,
}

/// Typed cold policy contract for ordered priority-rule lookup steps.
pub trait V3L0OrderedRulePolicy<Hot, Rule: 'static> {
    fn ordered_rules(&self) -> &'static [Rule];
    fn rule_accepts(&self, rule: &Rule, hot: &Hot) -> bool;
    fn no_match_error(&self) -> &'static str;
}

/// Shared `L0` chip step (`routecodex.v3.l0.match_ordered_rule`) resolving the
/// highest-precedence matching rule from a cold `@table:decisions` slice.
pub fn l0_match_ordered_rule<C, Hot, Rule: 'static>(
    cold: &C,
    hot: Hot,
) -> Result<V3L0MatchedRulePort<Hot, Rule>, String>
where
    C: V3L0OrderedRulePolicy<Hot, Rule>,
{
    let rule = ordered(cold.ordered_rules(), |row| cold.rule_accepts(row, &hot))
        .ok_or_else(|| cold.no_match_error().to_string())?;
    Ok(V3L0MatchedRulePort { hot, rule })
}

// --- L0 Chip 3: `routecodex.v3.l0.decide_flag_pla` ---------------------------

/// One PLA row: slice of optional boolean cells (`None` = don't-care) and typed output.
pub type V3L0FlagPlaRow<Out> = (&'static [Option<bool>], Out);

/// Evaluate a boolean fact slice against a mutually-exclusive PLA table (`decide_one`).
pub fn eval_slice_flag_pla<Out: Copy>(
    rows: &[V3L0FlagPlaRow<Out>],
    facts: &[bool],
    table_error: &'static str,
) -> Result<Out, String> {
    decide_one(
        rows,
        |(pattern, _)| {
            pattern.len() == facts.len()
                && pattern
                    .iter()
                    .zip(facts.iter())
                    .all(|(cell, actual)| cell.is_none_or(|expected| expected == *actual))
        },
        |(_, out)| *out,
    )
    .map_err(|_| table_error.to_string())
}

/// Typed cold policy contract for boolean fact-vector PLA adjudication steps.
pub trait V3L0FlagPlaPolicy<InPort, OutPort> {
    type Decision: Copy + 'static;
    type Flags: AsRef<[bool]>;

    fn pla_rows(&self) -> &'static [V3L0FlagPlaRow<Self::Decision>];
    fn extract_flags(&self, input: &InPort) -> Self::Flags;
    fn project_pla_output(
        &self,
        input: InPort,
        decision: Self::Decision,
    ) -> Result<OutPort, String>;
    fn pla_error(&self) -> &'static str;
}

/// Shared `L0` chip step (`routecodex.v3.l0.decide_flag_pla`) evaluating boolean
/// fact vectors against cold PLA tables across OAuth, Server closeout, and Refill circuits.
pub fn l0_decide_flag_pla<C, InPort, OutPort>(cold: &C, input: InPort) -> Result<OutPort, String>
where
    C: V3L0FlagPlaPolicy<InPort, OutPort>,
{
    let flags = cold.extract_flags(&input);
    let decision = eval_slice_flag_pla(cold.pla_rows(), flags.as_ref(), cold.pla_error())?;
    cold.project_pla_output(input, decision)
}

// --- L0 Chip 4: `routecodex.v3.l0.weighted_candidate_pick` -------------------

/// Strategy tag for unified `L0` candidate picking across VirtualRouter and Target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V3L0PickStrategy {
    PassthroughNone,
    DirectSlot,
    RoundRobin,
    PriorityFirst,
    WeightedSample,
    HrwAffinity,
}

/// Normalized stack-only candidate lane evaluated by the `L0` picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V3L0CandidateLane {
    pub eligible: bool,
    pub priority: i32,
    pub weight: u64,
    pub identity_hash: u64,
}

/// Flat request descriptor for `execute_l0_candidate_pick` (zero-branch table dispatch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V3L0PickRequest {
    pub strategy: V3L0PickStrategy,
    pub candidate_count: usize,
    pub direct_slot: Option<usize>,
    pub rr_cursor: u32,
    pub sample: u64,
    pub session_seed: u64,
}

/// Output of `execute_l0_candidate_pick`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V3L0PickResult {
    pub strategy: V3L0PickStrategy,
    pub chosen_index: Option<usize>,
    pub eligible_count: usize,
}

/// Deterministic weighted reservoir index picker over `0..count` (zero branches, zero heap).
pub fn pick_weighted_range(
    count: usize,
    deterministic_sample: u64,
    eligible_weight: impl Fn(usize) -> Option<u64>,
) -> Option<usize> {
    let total_weight = (0..count)
        .filter_map(|idx| eligible_weight(idx).map(|w| w.max(1)))
        .fold(0u64, u64::saturating_add);
    let initial_point = deterministic_sample % total_weight.max(1);
    let (_, winner, last_eligible) =
        (0..count).fold((initial_point, None, None), |(point, chosen, last), idx| {
            eligible_weight(idx)
                .map(|raw_w| {
                    let w = raw_w.max(1);
                    let next_chosen = chosen.or_else(|| (point < w).then_some(idx));
                    let next_point = chosen
                        .map(|_| point)
                        .unwrap_or_else(|| point.saturating_sub(w));
                    (next_point, next_chosen, Some(idx))
                })
                .unwrap_or((point, chosen, last))
        });
    winner.or(last_eligible)
}

/// Deterministic FNV-1a HRW (Highest Random Weight) index picker over `0..count`.
pub fn pick_hrw_range(
    count: usize,
    session_seed: u64,
    eligible_identity_weight: impl Fn(usize) -> Option<(u64, u64)>,
) -> Option<usize> {
    (0..count)
        .fold(None::<(usize, u128)>, |best, idx| {
            eligible_identity_weight(idx)
                .and_then(|(id_hash, weight)| {
                    let score = u128::from(fnv1a_pair_u64(session_seed, id_hash))
                        .saturating_mul(u128::from(weight.max(1)));
                    best.map(|(best_idx, best_score)| {
                        let choices = [(best_idx, best_score), (idx, score)];
                        choices[usize::from(score > best_score)]
                    })
                    .or(Some((idx, score)))
                })
                .or(best)
        })
        .map(|(idx, _)| idx)
}

fn max_eligible_priority(
    count: usize,
    lane_at: &dyn Fn(usize) -> V3L0CandidateLane,
) -> Option<i32> {
    (0..count)
        .filter_map(|idx| {
            let lane = lane_at(idx);
            lane.eligible.then_some(lane.priority)
        })
        .max()
}

fn kernel_passthrough(
    _req: &V3L0PickRequest,
    _max_prio: Option<i32>,
    _lane_at: &dyn Fn(usize) -> V3L0CandidateLane,
) -> Option<usize> {
    None
}

fn kernel_direct_slot(
    req: &V3L0PickRequest,
    _max_prio: Option<i32>,
    lane_at: &dyn Fn(usize) -> V3L0CandidateLane,
) -> Option<usize> {
    req.direct_slot
        .filter(|&slot| slot < req.candidate_count && lane_at(slot).eligible)
}

fn kernel_round_robin(
    req: &V3L0PickRequest,
    _max_prio: Option<i32>,
    lane_at: &dyn Fn(usize) -> V3L0CandidateLane,
) -> Option<usize> {
    let any_eligible = (0..req.candidate_count).any(|idx| lane_at(idx).eligible);
    (req.candidate_count > 0 && any_eligible)
        .then(|| (req.rr_cursor as usize) % req.candidate_count)
}

fn kernel_priority_first(
    req: &V3L0PickRequest,
    max_prio: Option<i32>,
    lane_at: &dyn Fn(usize) -> V3L0CandidateLane,
) -> Option<usize> {
    let top = max_prio?;
    (0..req.candidate_count).find(|&idx| {
        let lane = lane_at(idx);
        lane.eligible && lane.priority == top
    })
}

fn top_eligible_lane(
    lane_at: &dyn Fn(usize) -> V3L0CandidateLane,
    idx: usize,
    top: i32,
) -> Option<V3L0CandidateLane> {
    let lane = lane_at(idx);
    (lane.eligible && lane.priority == top).then_some(lane)
}

fn kernel_weighted_sample(
    req: &V3L0PickRequest,
    max_prio: Option<i32>,
    lane_at: &dyn Fn(usize) -> V3L0CandidateLane,
) -> Option<usize> {
    let top = max_prio?;
    pick_weighted_range(req.candidate_count, req.sample, |idx| {
        top_eligible_lane(lane_at, idx, top).map(|lane| lane.weight.max(1))
    })
}

fn kernel_hrw_affinity(
    req: &V3L0PickRequest,
    max_prio: Option<i32>,
    lane_at: &dyn Fn(usize) -> V3L0CandidateLane,
) -> Option<usize> {
    let top = max_prio?;
    pick_hrw_range(req.candidate_count, req.session_seed, |idx| {
        top_eligible_lane(lane_at, idx, top).map(|lane| (lane.identity_hash, lane.weight.max(1)))
    })
}

type PickKernelFn =
    fn(&V3L0PickRequest, Option<i32>, &dyn Fn(usize) -> V3L0CandidateLane) -> Option<usize>;

// @table:decisions object=L0CandidatePickStrategy module=fsm
const L0_PICK_STRATEGY_TABLE: &[(V3L0PickStrategy, PickKernelFn)] = &[
    (V3L0PickStrategy::PassthroughNone, kernel_passthrough),
    (V3L0PickStrategy::DirectSlot, kernel_direct_slot),
    (V3L0PickStrategy::RoundRobin, kernel_round_robin),
    (V3L0PickStrategy::PriorityFirst, kernel_priority_first),
    (V3L0PickStrategy::WeightedSample, kernel_weighted_sample),
    (V3L0PickStrategy::HrwAffinity, kernel_hrw_affinity),
];

/// Execute the unified `L0` candidate selection kernel without imperative branches.
pub fn execute_l0_candidate_pick(
    req: V3L0PickRequest,
    lane_at: impl Fn(usize) -> V3L0CandidateLane,
) -> Result<V3L0PickResult, String> {
    let eligible_count = (0..req.candidate_count)
        .filter(|&idx| lane_at(idx).eligible)
        .count();
    let max_prio = max_eligible_priority(req.candidate_count, &lane_at);
    let kernel = decide_one(
        L0_PICK_STRATEGY_TABLE,
        |(strategy, _)| *strategy == req.strategy,
        |(_, func)| *func,
    )
    .map_err(|_| "L0 candidate pick strategy table missing or ambiguous".to_string())?;
    let chosen_index = kernel(&req, max_prio, &lane_at);
    Ok(V3L0PickResult {
        strategy: req.strategy,
        chosen_index,
        eligible_count,
    })
}

/// Typed cold policy contract for `routecodex.v3.l0.weighted_candidate_pick`.
pub trait V3L0CandidatePickPolicy<InPort, OutPort> {
    fn prepare_pick(&self, input: &InPort) -> Result<V3L0PickRequest, String>;
    fn candidate_lane(&self, input: &InPort, index: usize) -> V3L0CandidateLane;
    fn finalize_pick(&self, input: InPort, picked: V3L0PickResult) -> Result<OutPort, String>;
}

/// Shared `L0` chip step (`routecodex.v3.l0.weighted_candidate_pick`) unifying
/// priority, round-robin, weighted reservoir, direct-slot, and FNV-1a HRW picking
/// across `routecodex.v3.route.classify_and_hit` and `routecodex.v3.target.select_and_lease_key`.
pub fn l0_weighted_candidate_pick<C, InPort, OutPort>(
    cold: &C,
    input: InPort,
) -> Result<OutPort, String>
where
    C: V3L0CandidatePickPolicy<InPort, OutPort>,
{
    let req = cold.prepare_pick(&input)?;
    let picked = execute_l0_candidate_pick(req, |idx| cold.candidate_lane(&input, idx))?;
    cold.finalize_pick(input, picked)
}

// --- L0 Chip 5: `routecodex.v3.l0.project_json_payload` -----------------------

/// Typed cold policy contract for payload projection + canonical JSON serialization steps.
pub trait V3L0JsonProjectionPolicy<In, Out> {
    fn project_payload(&self, input: In) -> Result<Out, String>;
    fn serialization_error(&self, error: serde_json::Error) -> String;
}

/// Shared `L0` chip step (`routecodex.v3.l0.project_json_payload`) projecting a typed
/// payload and serializing it into the DAGPipe `Value` envelope across Error05/Error06 circuits.
pub fn l0_project_json_payload<C, In, Out>(
    cold: &C,
    input: In,
) -> Result<(serde_json::Value, Out), String>
where
    C: V3L0JsonProjectionPolicy<In, Out>,
    Out: serde::Serialize,
{
    let projected = cold.project_payload(input)?;
    let value =
        serde_json::to_value(&projected).map_err(|error| cold.serialization_error(error))?;
    Ok((value, projected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weighted_and_hrw_pickers_respect_priority_and_weights() {
        let lanes = [
            V3L0CandidateLane {
                eligible: true,
                priority: 1,
                weight: 100,
                identity_hash: 11,
            },
            V3L0CandidateLane {
                eligible: true,
                priority: 2,
                weight: 1,
                identity_hash: 22,
            },
            V3L0CandidateLane {
                eligible: true,
                priority: 2,
                weight: 9,
                identity_hash: 33,
            },
        ];
        let weighted = execute_l0_candidate_pick(
            V3L0PickRequest {
                strategy: V3L0PickStrategy::WeightedSample,
                candidate_count: lanes.len(),
                direct_slot: None,
                rr_cursor: 0,
                sample: 5,
                session_seed: 0,
            },
            |i| lanes[i],
        )
        .unwrap();
        assert_eq!(weighted.chosen_index, Some(2));
        assert_eq!(weighted.eligible_count, 3);

        let prio_first = execute_l0_candidate_pick(
            V3L0PickRequest {
                strategy: V3L0PickStrategy::PriorityFirst,
                candidate_count: lanes.len(),
                direct_slot: None,
                rr_cursor: 0,
                sample: 0,
                session_seed: 0,
            },
            |i| lanes[i],
        )
        .unwrap();
        assert_eq!(prio_first.chosen_index, Some(1));
    }
}
