mod config;
mod operators;
mod skeleton;

pub use operators::board::patrol_policy as board_patrol_policy;
pub(crate) use operators::{
    adapters, board, ceo, context_operation, dashboard, federation, install_skills, reset,
    subagent,
};
pub(crate) use operators::ceo::{
    report_state as ceo_report_state, reporting_policy as ceo_reporting_policy,
    workspace_guidance as ceo_workspace_guidance,
};
pub use operators::cli as main_cli;
pub(crate) use operators::cli::context::*;
pub(crate) use operators::cli::dispatch::*;
pub(crate) use operators::cli::{
    autostart as main_autostart, ceo as main_ceo, context as main_context,
    live_closure as main_live_closure, machine as machine_cli, maintenance as main_maintenance,
};
pub(crate) use skeleton::{
    address, client, desktop_capability, health, host_runtime, identity, proto, scope, server,
};

fn main() {
    operators::cli::dispatch::dispatch();
}
