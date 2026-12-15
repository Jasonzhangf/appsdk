use super::*;
use pipeline_runtime::{catalog::bind_command, ontology::CompositeChip};
use std::vec::IntoIter;

type Handler = fn(&Path, IntoIter<String>);
type Route = (&'static [&'static str], Handler);

const GOAL: &[Route] = &[
    (&["apply"], goal_apply),
    (&["subscribe", "register"], goal_subscribe),
    (&["list"], goal_list),
    (&["status"], goal_status),
    (&["edit", "update"], goal_edit),
    (&["cancel"], goal_cancel),
    (&["prompt"], goal_prompt),
];
const HORIZON: &[Route] = &[
    (&["show", "brief"], show_options),
    (&["--json"], |root, _| longhorizon_show(root, true)),
];
const TASK: &[Route] = &[(&["block"], task::block)];

type Operations = pipeline_runtime::ontology::Actions<&'static str, Handler>;
fn actions(name: &str, routes: &'static [Route]) -> Operations {
    let rows = routes
        .iter()
        .flat_map(|(names, handler)| names.iter().map(move |name| (*name, *handler)))
        .collect::<Vec<_>>();
    crate::config::ontology::model()
        .and_then(|m| m.actions(name, &rows))
        .unwrap_or_else(|e| fail(e))
}
static GOAL_OPS: std::sync::LazyLock<Operations> =
    std::sync::LazyLock::new(|| actions("Goal", GOAL));
static HORIZON_OPS: std::sync::LazyLock<Operations> =
    std::sync::LazyLock::new(|| actions("LongHorizon", HORIZON));
static TASK_OPS: std::sync::LazyLock<Operations> =
    std::sync::LazyLock::new(|| actions("Task", TASK));

struct CommandSpec {
    routes: &'static Operations,
    unmatched: fn(Option<String>, IntoIter<String>) -> Result<(Handler, IntoIter<String>), String>,
}

type BoundHandler = (Handler, IntoIter<String>);
struct Context<'a> {
    root: &'a Path,
    spec: CommandSpec,
}

fn resolve(ctx: &Context, args: IntoIter<String>) -> Result<BoundHandler, String> {
    let (name, binding, args) = bind_command(args, |key| ctx.spec.routes.get(key));
    match binding {
        Some(handler) => Ok((handler, args)),
        None => (ctx.spec.unmatched)(name, args),
    }
}
fn invoke(ctx: &Context, (handler, args): BoundHandler) -> Result<(), String> {
    handler(ctx.root, args);
    Ok(())
}
pub(crate) fn goal_key(key: &str) -> bool {
    key == "help" || GOAL_OPS.get(key).is_some()
}
pub(super) fn graph() -> pipeline_runtime::ontology::Inspection {
    for operations in [&GOAL_OPS, &HORIZON_OPS, &TASK_OPS] {
        std::sync::LazyLock::force(operations);
    }
    pipeline().inspect()
}
#[appsdk_chip_compiler::compile_chips(typed)]
fn pipeline<'a>() -> impl CompositeChip<Context<'a>, IntoIter<String>, ()> {
    StaticChain::bind_chips(
        "appsdk.goal_commands",
        "args",
        "result",
        [
            Chip::new("resolve", "args", "binding", Effect::Pure, resolve),
            Chip::new("invoke", "binding", "result", Effect::External, invoke),
        ],
    )
}
fn dispatch(root: &Path, args: impl Iterator<Item = String>, spec: CommandSpec) {
    pipeline()
        .run(
            &Context { root, spec },
            args.collect::<Vec<_>>().into_iter(),
        )
        .unwrap_or_else(|e| fail(e));
}

pub(crate) fn handle_goal_command(root: &Path, args: impl Iterator<Item = String>) {
    state::bind().unwrap_or_else(|e| fail(e));
    dispatch(
        root,
        args,
        CommandSpec {
            routes: &GOAL_OPS,
            unmatched: |name, _| {
                Err(match name{
        Some(name)=>format!("UNKNOWN_GOAL_SUBCOMMAND:{name}"),
        None=>"USAGE: appsdk goal <apply|subscribe|list|status|cancel|edit|update|prompt> [options]".into(),
    })
            },
        },
    )
}
pub(crate) fn handle_longhorizon_command(root: &Path, args: impl Iterator<Item = String>) {
    dispatch(
        root,
        args,
        CommandSpec {
            routes: &HORIZON_OPS,
            unmatched: |name, args| {
                match name{
        None=>Ok((show_options,args)),
        Some(name)=>Err(format!("UNKNOWN_LONGHORIZON_SUBCOMMAND:{name} (USAGE: appsdk longhorizon show [--json])")),
    }
            },
        },
    )
}
pub(crate) fn handle_task_command(root: &Path, args: impl Iterator<Item = String>) {
    dispatch(
        root,
        args,
        CommandSpec {
            routes: &TASK_OPS,
            unmatched: |name, args| {
                Ok((
                    task::forward,
                    name.into_iter().chain(args).collect::<Vec<_>>().into_iter(),
                ))
            },
        },
    )
}
