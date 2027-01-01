//! Pure-Rust `wasmi` host wrapper for sealed WASM chips.

use super::policy::{REQUIRED_EXPORTS, SENTINEL_FAULT};
use wasmi::{Engine, Instance, Linker, Memory, Module, Store, TypedFunc};

pub(crate) struct ChipHost {
    store: Store<()>,
    memory: Memory,
    alloc: TypedFunc<i32, i32>,
    dealloc: TypedFunc<(i32, i32), ()>,
    eval: TypedFunc<(i32, i32, i32, i32, i32, i32), i64>,
    abi_version: i32,
    import_count: usize,
}

impl ChipHost {
    pub(crate) fn abi_version(&self) -> i32 {
        self.abi_version
    }

    pub(crate) fn import_count(&self) -> usize {
        self.import_count
    }

    pub(crate) fn load(wasm_bytes: &[u8]) -> Result<Self, String> {
        let engine = Engine::default();
        let module = Module::new(&engine, wasm_bytes)
            .map_err(|e| format!("failed to compile wasm module: {e}"))?;
        let import_count = module.imports().count();
        let mut store = Store::new(&engine, ());
        let linker = <Linker<()>>::new(&engine);
        let instance: Instance = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|e| format!("failed to instantiate wasm module: {e}"))?;
        for name in REQUIRED_EXPORTS {
            if instance.get_export(&store, name).is_none() {
                return Err(format!("Missing required export: {name}"));
            }
        }
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| "Missing required memory export".to_string())?;
        let abi_fn = instance
            .get_typed_func::<(), i32>(&store, "chip_abi_version")
            .map_err(|e| format!("chip_abi_version signature error: {e}"))?;
        let alloc = instance
            .get_typed_func::<i32, i32>(&store, "chip_alloc")
            .map_err(|e| format!("chip_alloc signature error: {e}"))?;
        let dealloc = instance
            .get_typed_func::<(i32, i32), ()>(&store, "chip_dealloc")
            .map_err(|e| format!("chip_dealloc signature error: {e}"))?;
        let eval = instance
            .get_typed_func::<(i32, i32, i32, i32, i32, i32), i64>(&store, "chip_eval")
            .map_err(|e| format!("chip_eval signature error: {e}"))?;
        let abi_version = abi_fn
            .call(&mut store, ())
            .map_err(|e| format!("chip_abi_version trap: {e}"))?;
        Ok(Self {
            store,
            memory,
            alloc,
            dealloc,
            eval,
            abi_version,
            import_count,
        })
    }

    pub(super) fn alloc_write(&mut self, bytes: &[u8]) -> Result<(i32, i32), String> {
        if bytes.is_empty() {
            return Ok((0, 0));
        }
        let len = bytes.len() as i32;
        let ptr = self
            .alloc
            .call(&mut self.store, len)
            .map_err(|e| format!("chip_alloc({len}) trap: {e}"))?;
        if ptr <= 0 {
            return Err(format!("chip_alloc({len}) returned null"));
        }
        let start = ptr as usize;
        let end = start + bytes.len();
        self.memory.data_mut(&mut self.store)[start..end].copy_from_slice(bytes);
        Ok((ptr, len))
    }

    pub(super) fn alloc_filled(&mut self, len: usize, fill: u8) -> Result<(i32, i32), String> {
        if len == 0 {
            return Ok((0, 0));
        }
        let ptr = self
            .alloc
            .call(&mut self.store, len as i32)
            .map_err(|e| format!("chip_alloc({len}) trap: {e}"))?;
        if ptr <= 0 {
            return Err(format!("chip_alloc({len}) returned null"));
        }
        let start = ptr as usize;
        self.memory.data_mut(&mut self.store)[start..start + len].fill(fill);
        Ok((ptr, len as i32))
    }

    pub(super) fn free_buf(&mut self, buf: (i32, i32)) {
        if buf.0 != 0 && buf.1 != 0 {
            let _ = self.dealloc.call(&mut self.store, buf);
        }
    }

    pub(super) fn mem_bytes(&self) -> usize {
        self.memory.data(&self.store).len()
    }

    pub(super) fn read_slice(&self, ptr: i32, len: usize) -> Vec<u8> {
        let start = ptr as usize;
        self.memory.data(&self.store)[start..start + len].to_vec()
    }

    pub(super) fn call_eval(
        &mut self,
        args: (i32, i32, i32, i32, i32, i32),
    ) -> Result<i64, wasmi::Error> {
        self.eval.call(&mut self.store, args)
    }

    pub(super) fn run_once(
        &mut self,
        table: &[u8],
        input: &[u8],
        out_cap: usize,
    ) -> Result<(i64, Option<String>, bool), String> {
        let t = self.alloc_write(table)?;
        let inp = self.alloc_write(input)?;
        let out = self.alloc_filled(out_cap, SENTINEL_FAULT)?;
        let res = (|| {
            let code = self
                .call_eval((t.0, t.1, inp.0, inp.1, out.0, out.1))
                .map_err(|e| format!("chip_eval trap: {e}"))?;
            let slice = self.read_slice(out.0, out.1 as usize);
            let untouched = slice.iter().all(|b| *b == SENTINEL_FAULT);
            let output = if code >= 0 {
                let s = String::from_utf8(slice[..code as usize].to_vec())
                    .map_err(|e| format!("chip_eval output invalid UTF-8: {e}"))?;
                Some(s)
            } else {
                None
            };
            Ok((code, output, untouched))
        })();
        self.free_buf(out);
        self.free_buf(inp);
        self.free_buf(t);
        res
    }
}
