use super::*;
use std::ops::ControlFlow::{Break, Continue};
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

struct CommandSpec {
    routes: &'static [Route],
    unmatched: fn(Option<String>, IntoIter<String>) -> Result<(Handler, IntoIter<String>), String>,
}

enum Invocation {
    Input(IntoIter<String>),
    Bound(Handler, IntoIter<String>),
}
type Step = Result<ControlFlow<(), Invocation>, String>;
struct Context<'a> {
    root: &'a Path,
    spec: CommandSpec,
}

fn resolve(ctx: &Context, state: Invocation) -> Step {
    let Invocation::Input(mut args) = state else {
        return Err("GOAL_EXPECTED_INPUT".into());
    };
    let name = args.next();
    let binding = table_engine::find_rule(ctx.spec.routes, |(names, _)| {
        name.as_deref().is_some_and(|n| names.contains(&n))
    })?;
    let (handler, args) = match binding {
        Some((_, handler)) => (*handler, args),
        None => (ctx.spec.unmatched)(name, args)?,
    };
    Ok(Continue(Invocation::Bound(handler, args)))
}
fn invoke(ctx: &Context, state: Invocation) -> Step {
    let Invocation::Bound(handler, args) = state else {
        return Err("GOAL_EXPECTED_BINDING".into());
    };
    handler(ctx.root, args);
    Ok(Break(()))
}
pub(crate) fn goal_key(key: &str) -> bool {
    key == "help"
        || table_engine::find_rule(GOAL, |(keys, _)| keys.contains(&key))
            .unwrap_or_else(|e| fail(e))
            .is_some()
}
pub(super) fn graph() -> pipeline_runtime::Graph {
    pipeline().graph().clone()
}
fn pipeline<'a>() -> CompiledChain<Context<'a>, Invocation, (), 2> {
    bind_chips::<Context, Invocation, (), 2>(
        "appsdk.goal_commands",
        "args",
        "result",
        [
            Chip::new("resolve", "args", "binding", Effect::Pure, resolve),
            Chip::new("invoke", "binding", "result", Effect::External, invoke),
        ],
    )
    .unwrap_or_else(|e| fail(e.to_string()))
}
fn dispatch(root: &Path, args: impl Iterator<Item = String>, spec: CommandSpec) {
    pipeline()
        .run(
            &Context { root, spec },
            Invocation::Input(args.collect::<Vec<_>>().into_iter()),
        )
        .unwrap_or_else(|e| fail(e));
}

pub(crate) fn handle_goal_command(root: &Path, args: impl Iterator<Item = String>) {
    dispatch(
        root,
        args,
        CommandSpec {
            routes: GOAL,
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
            routes: HORIZON,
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
            routes: TASK,
            unmatched: |name, args| {
                Ok((
                    task::forward,
                    name.into_iter().chain(args).collect::<Vec<_>>().into_iter(),
                ))
            },
        },
    )
}
