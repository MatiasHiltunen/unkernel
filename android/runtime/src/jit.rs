// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::collections::HashMap;

use wasmtime::{Caller, Linker, Module, Ref, Result, Table, ensure, format_err};

use crate::Host;
use crate::guest_memory::region;

// Wasmtime owns instances until their store drops, even after kwemu
// restores a slot. Limit total compilations over the lifetime of one VM.
const MAX_COMPILES: usize = 2048;
const MAX_WASM_BYTES: usize = 32 * 1024;
const CAPS: u32 = 1 | 2 | 16 | 32; // available, memory32, table, fixed SIMD

#[derive(Default)]
pub struct Jit {
    pub table: Option<Table>,
    originals: HashMap<u64, Ref>,
    compiles: usize,
}

pub fn link(linker: &mut Linker<Host>) -> Result<()> {
    linker.func_wrap(
        "unkernel",
        "kw_host_jit_caps",
        |caller: Caller<'_, Host>| {
            if caller.data().jit.table.is_some() {
                CAPS
            } else {
                0
            }
        },
    )?;
    linker.func_wrap(
        "unkernel",
        "kw_host_jit_compile",
        |mut caller: Caller<'_, Host>, ptr: u64, len: u64, slot: u32, _: u32| -> i32 {
            if compile(&mut caller, ptr as usize, len as usize, u64::from(slot)).is_ok() {
                0
            } else {
                -1 // kwemu keeps interpreting the block.
            }
        },
    )?;
    linker.func_wrap(
        "unkernel",
        "kw_host_jit_free",
        |mut caller: Caller<'_, Host>, slot: u32| -> Result<()> {
            let jit = &mut caller.data_mut().jit;
            let table = jit.table;
            let slot = u64::from(slot);
            if let (Some(table), Some(original)) = (table, jit.originals.remove(&slot)) {
                table.set(&mut caller, slot, original)?;
            }
            Ok(())
        },
    )?;
    Ok(())
}

fn compile(caller: &mut Caller<'_, Host>, ptr: usize, len: usize, slot: u64) -> Result<()> {
    let host = caller.data();
    let table = host
        .jit
        .table
        .ok_or_else(|| format_err!("kwemu JIT unavailable"))?;
    ensure!(
        host.jit.compiles < MAX_COMPILES,
        "kwemu JIT budget exhausted"
    );
    ensure!(
        (1..=MAX_WASM_BYTES).contains(&len),
        "invalid kwemu JIT module"
    );
    let Some(original) = table.get(&mut *caller, slot) else {
        return Err(format_err!("invalid kwemu JIT table slot"));
    };
    let memory = caller.data().memory();
    let engine = caller.engine().clone();
    let module = Module::new(&engine, region(memory.data(&*caller), ptr, len)?)?;
    // A failed instantiation can also leave allocations in the store.
    caller.data_mut().jit.compiles += 1;
    let mut linker = Linker::new(&engine);
    linker.define(&*caller, "env", "memory", memory)?;
    linker.define(&*caller, "env", "table", table)?;
    let instance = linker.instantiate(&mut *caller, &module)?;
    let function = instance.get_typed_func::<(i64, i64, i64, i64), i64>(&mut *caller, "f")?;
    table.set(&mut *caller, slot, Ref::Func(Some(*function.func())))?;
    caller
        .data_mut()
        .jit
        .originals
        .entry(slot)
        .or_insert(original);
    Ok(())
}
