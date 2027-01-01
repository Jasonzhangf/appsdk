//! Deterministic wave-based DAG execution runtime.

use crate::compiler::CompiledGraph;
use crate::runtime_exec::{execute_node_guarded, NodeOutcome, NodeTask};
use crate::runtime_items::{call_user, fail_execution};
use crate::runtime_types::{
    ArcValue, Cancellation, ErrorKind, Event, ExecutionFailure, ExecutionResult, Hook, RuntimeError,
};
use crate::schema::{ArcId, Identity};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::thread;

pub struct Runtime {
    capabilities: BTreeSet<String>,
    hooks: Vec<Arc<dyn Hook>>,
    max_parallelism: NonZeroUsize,
}

impl Runtime {
    pub fn new(capabilities: BTreeSet<String>) -> Self {
        Self {
            capabilities,
            hooks: Vec::new(),
            max_parallelism: NonZeroUsize::new(1).expect("one is nonzero"),
        }
    }

    /// Sets the maximum number of independent nodes executed concurrently.
    /// The default is one, so parallel execution must be explicitly enabled.
    pub fn with_max_parallelism(mut self, max_parallelism: NonZeroUsize) -> Self {
        self.max_parallelism = max_parallelism;
        self
    }

    pub fn add_hook(&mut self, hook: impl Hook + 'static) {
        self.hooks.push(Arc::new(hook));
    }

    pub fn run(
        &self,
        graph: &CompiledGraph,
        identity: Identity,
        inputs: HashMap<ArcId, Value>,
        cancellation: &Cancellation,
    ) -> Result<ExecutionResult, ExecutionFailure> {
        validate_identity(&identity, graph)?;
        let mut journal = vec![Event::ExecutionStarted {
            identity: identity.clone(),
            graph_id: graph.id.clone(),
            graph_version: graph.version.clone(),
        }];
        let mut arcs = seed_input_arcs(graph, &inputs, &mut journal)?;
        for wave in &graph.waves {
            check_cancelled(cancellation, &mut journal)?;
            for node_id in wave {
                journal.push(Event::NodeScheduled {
                    node_id: node_id.clone(),
                });
            }
            let tasks = build_wave_tasks(graph, wave, &arcs, &identity);
            let outcomes = self.run_wave_tasks(graph, tasks, &identity);
            self.record_wave_outcomes(outcomes, &mut arcs, &mut journal)?;
        }
        check_cancelled(cancellation, &mut journal)?;
        journal.push(Event::ExecutionCompleted);
        let outputs = graph
            .outputs
            .iter()
            .map(|id| {
                (
                    id.clone(),
                    arcs.get(id).expect("compiled output exists").clone(),
                )
            })
            .collect();
        Ok(ExecutionResult {
            identity,
            outputs,
            journal,
        })
    }

    fn run_wave_tasks(
        &self,
        graph: &CompiledGraph,
        tasks: Vec<NodeTask>,
        identity: &Identity,
    ) -> Vec<NodeOutcome> {
        let mut outcomes = Vec::with_capacity(tasks.len());
        if self.max_parallelism.get() == 1 {
            for task in tasks {
                let compiled = graph.nodes.get(&task.node_id).expect("compiled node");
                outcomes.push(execute_node_guarded(
                    compiled,
                    task,
                    identity,
                    &self.capabilities,
                    &self.hooks,
                ));
            }
            return outcomes;
        }
        for batch in tasks.chunks(self.max_parallelism.get()) {
            outcomes.extend(self.run_wave_batch(graph, batch, identity));
        }
        outcomes
    }

    fn run_wave_batch(
        &self,
        graph: &CompiledGraph,
        batch: &[NodeTask],
        identity: &Identity,
    ) -> Vec<NodeOutcome> {
        thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .map(|task| {
                    let compiled = graph.nodes.get(&task.node_id).expect("compiled node");
                    let task = task.clone();
                    let capabilities = &self.capabilities;
                    let hooks = &self.hooks;
                    scope.spawn(move || {
                        execute_node_guarded(compiled, task, identity, capabilities, hooks)
                    })
                })
                .collect();
            handles
                .into_iter()
                .zip(batch)
                .map(|(handle, task)| {
                    handle.join().unwrap_or_else(|_| {
                        NodeOutcome::failed(
                            task.node_id.clone(),
                            Vec::new(),
                            RuntimeError::new(ErrorKind::Operator, "node worker panicked"),
                        )
                    })
                })
                .collect::<Vec<_>>()
        })
    }

    fn record_wave_outcomes(
        &self,
        outcomes: Vec<NodeOutcome>,
        arcs: &mut HashMap<ArcId, ArcValue>,
        journal: &mut Vec<Event>,
    ) -> Result<(), ExecutionFailure> {
        let mut primary_error = None;
        for mut outcome in outcomes {
            journal.append(&mut outcome.events);
            if let Some(output) = outcome.output {
                arcs.insert(output.id.clone(), output);
            }
            if let Some(error) = outcome.error {
                journal.push(Event::NodeFailed {
                    node_id: outcome.node_id.clone(),
                    error_kind: error.kind,
                });
                let reported_error = self.report_node_error(&outcome.node_id, error);
                if primary_error.is_none() {
                    primary_error = Some(reported_error);
                }
            }
        }
        if let Some(error) = primary_error {
            journal.push(Event::ExecutionFailed {
                error_kind: error.kind,
            });
            return Err(ExecutionFailure::new(error, std::mem::take(journal)));
        }
        Ok(())
    }

    fn report_node_error(&self, node_id: &str, error: RuntimeError) -> RuntimeError {
        for hook in &self.hooks {
            if let Err(hook_error) = call_user(ErrorKind::Hook, "on_error hook", || {
                hook.on_error(node_id, &error)
            }) {
                return RuntimeError::new(
                    ErrorKind::Hook,
                    format!("{}; on_error hook failed: {hook_error}", error.message),
                );
            }
        }
        error
    }
}

fn validate_identity(identity: &Identity, graph: &CompiledGraph) -> Result<(), ExecutionFailure> {
    if identity.project_id.is_empty()
        || identity.execution_id.is_empty()
        || identity.attempt_id.is_empty()
    {
        return Err(fail_execution(
            RuntimeError::new(
                ErrorKind::Graph,
                "project, execution, and attempt identity are required",
            ),
            vec![],
        ));
    }
    if identity.graph_id != graph.id || identity.graph_version != graph.version {
        return Err(fail_execution(
            RuntimeError::new(
                ErrorKind::Graph,
                "execution identity does not match compiled graph",
            ),
            vec![],
        ));
    }
    Ok(())
}

fn seed_input_arcs(
    graph: &CompiledGraph,
    inputs: &HashMap<ArcId, Value>,
    journal: &mut Vec<Event>,
) -> Result<HashMap<ArcId, ArcValue>, ExecutionFailure> {
    let mut arcs = HashMap::<ArcId, ArcValue>::new();
    for contract in &graph.inputs {
        let Some(payload) = inputs.get(&contract.id).cloned() else {
            return Err(fail_execution(
                RuntimeError::new(
                    ErrorKind::Input,
                    format!("missing graph input ARC `{}`", contract.id),
                ),
                std::mem::take(journal),
            ));
        };
        if !contract.schema.accepts(&payload) {
            return Err(fail_execution(
                RuntimeError::new(
                    ErrorKind::Input,
                    format!("graph input ARC `{}` violates schema", contract.id),
                ),
                std::mem::take(journal),
            ));
        }
        arcs.insert(
            contract.id.clone(),
            ArcValue {
                id: contract.id.clone(),
                version: 1,
                schema: contract.schema.clone(),
                payload,
            },
        );
    }
    if let Some(extra) = inputs
        .keys()
        .find(|id| !graph.inputs.iter().any(|input| input.id == **id))
    {
        return Err(fail_execution(
            RuntimeError::new(
                ErrorKind::Input,
                format!("undeclared graph input ARC `{extra}`"),
            ),
            std::mem::take(journal),
        ));
    }
    Ok(arcs)
}

fn check_cancelled(
    cancellation: &Cancellation,
    journal: &mut Vec<Event>,
) -> Result<(), ExecutionFailure> {
    if cancellation.is_cancelled() {
        journal.push(Event::Cancelled);
        journal.push(Event::ExecutionFailed {
            error_kind: ErrorKind::Cancelled,
        });
        return Err(ExecutionFailure::new(
            RuntimeError::new(ErrorKind::Cancelled, "execution cancelled"),
            std::mem::take(journal),
        ));
    }
    Ok(())
}

fn build_wave_tasks(
    graph: &CompiledGraph,
    wave: &[String],
    arcs: &HashMap<ArcId, ArcValue>,
    identity: &Identity,
) -> Vec<NodeTask> {
    wave.iter()
        .map(|node_id| {
            let compiled = graph.nodes.get(node_id).expect("compiled node exists");
            let inputs = compiled
                .node
                .inputs
                .iter()
                .map(|arc_id| {
                    arcs.get(arc_id)
                        .map(|arc| {
                            (
                                arc.payload.clone(),
                                format!(
                                    "arc://{}/{}@{}",
                                    identity.execution_id, arc.id, arc.version
                                ),
                            )
                        })
                        .ok_or_else(|| {
                            RuntimeError::new(
                                ErrorKind::Input,
                                format!("ARC `{arc_id}` is not available to node `{node_id}`"),
                            )
                        })
                })
                .collect::<Result<Vec<_>, _>>();
            NodeTask {
                node_id: node_id.clone(),
                inputs,
            }
        })
        .collect()
}
