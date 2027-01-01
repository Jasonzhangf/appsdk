//! Shared zero-DOM streaming serialization adapters and wire envelope type.

use crate::model::{StaticPrefixInput, WireProtocol};
use chip_wasm_abi::Utf8ChunkBuffer;
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};

#[derive(Serialize)]
pub(crate) struct EphemeralCacheControl {
    #[serde(rename = "type")]
    pub(crate) kind: &'static str,
}

pub(crate) const EPHEMERAL_CACHE_CONTROL: EphemeralCacheControl =
    EphemeralCacheControl { kind: "ephemeral" };

pub(crate) struct ExtraObjectFields<'a> {
    pub(crate) extra: Option<&'a Value>,
    pub(crate) reserved: &'static [&'static str],
}

impl Serialize for ExtraObjectFields<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(Value::Object(map)) = self.extra else {
            return serializer.serialize_map(Some(0))?.end();
        };
        let mut ser = serializer.serialize_map(None)?;
        for (k, v) in map {
            if !self.reserved.contains(&k.as_str()) {
                ser.serialize_entry(k.as_str(), v)?;
            }
        }
        ser.end()
    }
}

pub(crate) struct FmtWriteAdapter<'a, 'b> {
    fmt: &'a mut fmt::Formatter<'b>,
    utf8: Utf8ChunkBuffer,
}

impl<'a, 'b> FmtWriteAdapter<'a, 'b> {
    fn new(fmt: &'a mut fmt::Formatter<'b>) -> Self {
        Self {
            fmt,
            utf8: Utf8ChunkBuffer::default(),
        }
    }
}

impl Write for FmtWriteAdapter<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let fmt = &mut self.fmt;
        self.utf8.push_bytes(buf, |chunk| match chunk {
            Ok(s) => fmt
                .write_str(s)
                .map_err(|e| io::Error::new(io::ErrorKind::Other, e)),
            Err(_) => Err(io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8")),
        })
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct JsonDisplayMap<'a>(&'a BTreeMap<String, Value>);
impl fmt::Display for JsonDisplayMap<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut adapter = FmtWriteAdapter::new(f);
        serde_json::to_writer(&mut adapter, self.0).map_err(|_| fmt::Error)?;
        if adapter.utf8.has_pending() {
            return Err(fmt::Error);
        }
        Ok(())
    }
}

pub(crate) struct JsonStringifiedMap<'a>(pub(crate) &'a BTreeMap<String, Value>);
impl Serialize for JsonStringifiedMap<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&JsonDisplayMap(self.0))
    }
}

pub(crate) fn join_static_prefix<'a>(sp: Option<&'a StaticPrefixInput>) -> Option<Cow<'a, str>> {
    let sp = sp?;
    match (
        sp.global_text.trim().is_empty(),
        sp.scope_text.trim().is_empty(),
    ) {
        (true, true) => None,
        (false, true) => Some(Cow::Borrowed(sp.global_text.as_str())),
        (true, false) => Some(Cow::Borrowed(sp.scope_text.as_str())),
        (false, false) => Some(Cow::Owned(format!(
            "{}\n\n{}",
            sp.global_text, sp.scope_text
        ))),
    }
}

#[derive(Serialize)]
pub(crate) struct EncodedWireEnvelope<'a, B: Serialize> {
    pub(crate) protocol: WireProtocol,
    pub(crate) url: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: B,
    pub(crate) stream: bool,
    pub(crate) wire_to_internal_tools: BTreeMap<String, String>,
    pub(crate) breakpoint_count: u8,
    pub(crate) system_block_count: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) _marker: Option<&'a str>,
}
