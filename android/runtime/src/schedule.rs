// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::collections::HashMap;

use wasmtime::{Caller, Instance, Linker, Memory, Result, Store, TypedFunc, ensure, format_err};

use crate::Host;
use crate::guest_memory::{array, region, write};

const STACK_START: usize = 8;
const PARKED_BYTES_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Switch {
    prev: i64,
    next: i64,
    next_is_new: bool,
    prev_is_dead: bool,
}

#[derive(Clone, Copy)]
enum Entry {
    Boot,
    Fork(i64, i64),
}

struct Parked {
    entry: Entry,
    stack: Vec<u8>,
}

pub struct Continuations {
    memory: Memory,
    start_unwind: TypedFunc<i32, ()>,
    stop_rewind: TypedFunc<(), ()>,
}

#[derive(Default)]
pub struct Scheduler {
    pub imports: Option<Continuations>,
    outgoing: Option<Switch>,
    incoming: Option<i64>,
}

pub fn link(linker: &mut Linker<Host>) -> Result<()> {
    linker.func_wrap(
        "unkernel",
        "wasm_switch_to",
        |mut caller: Caller<'_, Host>,
         prev: i64,
         next: i64,
         fresh: i32,
         dead: i32|
         -> Result<i64> {
            caller.data().check_stop()?;
            let scheduler = &mut caller.data_mut().scheduler;
            let imports = scheduler
                .imports
                .as_ref()
                .expect("scheduler initialized before boot");
            if let Some(previous) = scheduler.incoming.take() {
                let stop = imports.stop_rewind.clone();
                stop.call(&mut caller, ())?;
                return Ok(previous);
            }

            ensure!(scheduler.outgoing.is_none(), "pending kernel task switch");
            scheduler.outgoing = Some(Switch {
                prev,
                next,
                next_is_new: fresh != 0,
                prev_is_dead: dead != 0,
            });
            let start = imports.start_unwind.clone();
            let stack = imports.memory;
            let bytes = stack.data_mut(&mut caller);
            let end = bytes.len() as u32;
            write(bytes, 0, &(STACK_START as u32).to_le_bytes())?;
            write(bytes, 4, &end.to_le_bytes())?;
            start.call(&mut caller, 0)?;
            Ok(0) // Asyncify unwinds before the caller consumes this value.
        },
    )?;
    Ok(())
}

pub fn run(store: &mut Store<Host>, instance: Instance) -> Result<()> {
    let stack = instance
        .get_memory(&mut *store, "__kw_asyncify_memory")
        .ok_or_else(|| format_err!("kernel needs the Android Asyncify transform"))?;
    let start = instance.get_typed_func::<(), ()>(&mut *store, "_start")?;
    let fork = instance.get_typed_func::<(i64, i64), ()>(&mut *store, "ret_from_fork")?;
    let stop_unwind = instance.get_typed_func::<(), ()>(&mut *store, "asyncify_stop_unwind")?;
    let start_rewind = instance.get_typed_func::<i32, ()>(&mut *store, "asyncify_start_rewind")?;
    store.data_mut().scheduler.imports = Some(Continuations {
        memory: stack,
        start_unwind: instance.get_typed_func::<i32, ()>(&mut *store, "asyncify_start_unwind")?,
        stop_rewind: instance.get_typed_func::<(), ()>(&mut *store, "asyncify_stop_rewind")?,
    });

    let mut parked = HashMap::<i64, Parked>::new();
    let mut parked_bytes = 0;
    let mut entry = Entry::Boot;
    loop {
        match entry {
            Entry::Boot => start.call(&mut *store, ())?,
            Entry::Fork(prev, next) => fork.call(&mut *store, (prev, next))?,
        }

        let switch = store
            .data_mut()
            .scheduler
            .outgoing
            .take()
            .ok_or_else(|| format_err!("kernel task returned without switching"))?;
        ensure!(
            store.data().scheduler.incoming.is_none(),
            "kernel failed to rewind its task"
        );
        stop_unwind.call(&mut *store, ())?;
        if !switch.prev_is_dead {
            let bytes = stack.data(&*store);
            let end = u32::from_le_bytes(array(bytes, 0)?) as usize;
            ensure!(end >= STACK_START, "invalid Asyncify stack cursor");
            let data = region(bytes, STACK_START, end - STACK_START)?;
            // Only the live portion is parked, leaving one reusable scratch
            // memory for all switches and no reserved guest RAM per task.
            ensure!(
                parked_bytes + data.len() <= PARKED_BYTES_LIMIT,
                "too many parked kernel stacks"
            );
            parked_bytes += data.len();
            let saved = Parked {
                entry,
                stack: data.to_vec(),
            };
            ensure!(
                parked.insert(switch.prev, saved).is_none(),
                "kernel task is already parked"
            );
        }

        if switch.next_is_new {
            if let Some(old) = parked.remove(&switch.next) {
                parked_bytes -= old.stack.len();
            }
            entry = Entry::Fork(switch.prev, switch.next);
        } else {
            let saved = parked
                .remove(&switch.next)
                .ok_or_else(|| format_err!("switch to unknown kernel task {:#x}", switch.next))?;
            entry = saved.entry;
            parked_bytes -= saved.stack.len();
            let bytes = stack.data_mut(&mut *store);
            write(bytes, STACK_START, &saved.stack)?;
            write(
                bytes,
                0,
                &((STACK_START + saved.stack.len()) as u32).to_le_bytes(),
            )?;
            store.data_mut().scheduler.incoming = Some(switch.prev);
            start_rewind.call(&mut *store, 0)?;
        }
    }
}
