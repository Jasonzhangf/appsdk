use pipeline_runtime::{EffectReplay, Operator, OperatorContext, ValueType};
use serde_json::Value;

include!(concat!(env!("OUT_DIR"), "/embedded_dagpipe.rs"));

pub(super) fn embedded_graph_paths() -> [(&'static str, &'static str); EMBEDDED_GRAPH_PATHS.len()] {
    EMBEDDED_GRAPH_PATHS
}

pub(super) fn design_graph_operator_names() -> [&'static str; DESIGN_GRAPH_OPERATOR_NAMES.len()] {
    DESIGN_GRAPH_OPERATOR_NAMES
}

pub(super) fn design_graph_ids() -> [&'static str; DESIGN_GRAPH_IDS.len()] {
    DESIGN_GRAPH_IDS
}

pub(super) struct DesignGraphOperator {
    pub(super) name: &'static str,
    pub(super) version: &'static str,
}

impl Operator for DesignGraphOperator {
    fn name(&self) -> &'static str {
        self.name
    }

    fn version(&self) -> &'static str {
        self.version
    }

    fn input_type(&self) -> ValueType {
        ValueType::Any
    }

    fn output_type(&self) -> ValueType {
        ValueType::Any
    }

    fn replay(&self) -> EffectReplay {
        EffectReplay::NonReplayable
    }

    fn execute(&self, _input: Value, _context: &OperatorContext) -> Result<Value, String> {
        Err("DAGPIPE_DESIGN_OPERATOR_NOT_EXECUTABLE".to_owned())
    }
}
