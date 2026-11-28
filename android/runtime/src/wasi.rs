// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use wasmtime::{Caller, Linker, Result};

use crate::guest_memory::{array, check_count, iov, region, region_mut, write};
use crate::{Exit, Host, deliver_interrupts};

const MODULE: &str = "wasi_snapshot_preview1";
const AGAIN: u32 = 6;
const BADF: u32 = 8;
const INVAL: u32 = 28;
const IO: u32 = 29;
const NOENT: u32 = 44;
const NOTDIR: u32 = 54;
const ROFS: u32 = 69;

const ROOT: u32 = 3;
const INITRD: u32 = 4;

pub fn link(linker: &mut Linker<Host>) -> Result<()> {
    linker.func_wrap(
        MODULE,
        "args_sizes_get",
        |mut caller: Caller<'_, Host>, argc: u32, size: u32| -> Result<u32> {
            let memory = caller.data().memory();
            let (bytes, host) = memory.data_and_store_mut(&mut caller);
            let length = host.args.iter().map(Vec::len).sum::<usize>() as u32;
            write(
                bytes,
                argc as usize,
                &(host.args.len() as u32).to_le_bytes(),
            )?;
            write(bytes, size as usize, &length.to_le_bytes())?;
            Ok(0)
        },
    )?;
    linker.func_wrap(
        MODULE,
        "args_get",
        |mut caller: Caller<'_, Host>, argv: u32, buf: u32| -> Result<u32> {
            let memory = caller.data().memory();
            let (bytes, host) = memory.data_and_store_mut(&mut caller);
            let mut cursor = buf as usize;
            for (i, value) in host.args.iter().enumerate() {
                write(bytes, argv as usize + 4 * i, &(cursor as u32).to_le_bytes())?;
                write(bytes, cursor, value)?;
                cursor += value.len();
            }
            Ok(0)
        },
    )?;
    linker.func_wrap(
        MODULE,
        "clock_time_get",
        |mut caller: Caller<'_, Host>, clock_id: u32, _: u64, out: u32| -> Result<u32> {
            caller.data().check_stop()?;
            deliver_interrupts(&mut caller)?;
            let Some(ns) = clock(caller.data(), clock_id) else {
                return Ok(INVAL);
            };
            let memory = caller.data().memory();
            write(
                memory.data_mut(&mut caller),
                out as usize,
                &ns.to_le_bytes(),
            )?;
            Ok(0)
        },
    )?;
    linker.func_wrap(
        MODULE,
        "random_get",
        |mut caller: Caller<'_, Host>, ptr: u32, len: u32| -> Result<u32> {
            let memory = caller.data().memory();
            let bytes = region_mut(memory.data_mut(&mut caller), ptr as usize, len as usize)?;
            Ok(if getrandom::fill(bytes).is_ok() {
                0
            } else {
                IO
            })
        },
    )?;
    linker.func_wrap(MODULE, "fd_write", fd_write)?;
    linker.func_wrap(MODULE, "fd_read", fd_read)?;
    linker.func_wrap(
        MODULE,
        "fd_close",
        |mut caller: Caller<'_, Host>, fd: u32| -> u32 {
            if fd != INITRD || caller.data_mut().initrd_pos.take().is_none() {
                BADF
            } else {
                0
            }
        },
    )?;
    linker.func_wrap(
        MODULE,
        "fd_prestat_get",
        |mut caller: Caller<'_, Host>, fd: u32, out: u32| -> Result<u32> {
            if fd != ROOT {
                return Ok(BADF);
            }
            let memory = caller.data().memory();
            write(
                memory.data_mut(&mut caller),
                out as usize,
                &[0, 0, 0, 0, 1, 0, 0, 0],
            )?;
            Ok(0)
        },
    )?;
    linker.func_wrap(
        MODULE,
        "fd_prestat_dir_name",
        |mut caller: Caller<'_, Host>, fd: u32, out: u32, len: u32| -> Result<u32> {
            if fd != ROOT {
                return Ok(BADF);
            }
            if len == 0 {
                return Ok(INVAL);
            }
            let memory = caller.data().memory();
            write(memory.data_mut(&mut caller), out as usize, b"/")?;
            Ok(0)
        },
    )?;
    linker.func_wrap(
        MODULE,
        "fd_filestat_get",
        |mut caller: Caller<'_, Host>, fd: u32, out: u32| -> Result<u32> {
            let host = caller.data();
            let (filetype, size) = match fd {
                0..=2 => (2, 0),
                ROOT => (3, 0),
                INITRD if host.initrd_pos.is_some() => (4, host.initrd.len() as u64),
                _ => return Ok(BADF),
            };
            let mut stat = [0; 64];
            stat[16] = filetype;
            stat[24] = 1; // nlink
            stat[32..40].copy_from_slice(&size.to_le_bytes());
            let memory = host.memory();
            write(memory.data_mut(&mut caller), out as usize, &stat)?;
            Ok(0)
        },
    )?;
    linker.func_wrap(MODULE, "path_open", path_open)?;
    linker.func_wrap(MODULE, "poll_oneoff", poll_oneoff)?;
    linker.func_wrap(
        MODULE,
        "sched_yield",
        |mut caller: Caller<'_, Host>| -> Result<u32> {
            caller.data().check_stop()?;
            deliver_interrupts(&mut caller)?;
            std::thread::yield_now();
            Ok(0)
        },
    )?;
    linker.func_wrap(MODULE, "proc_exit", |code: i32| -> Result<()> {
        Err(wasmtime::Error::new(Exit::Guest(code)))
    })?;
    Ok(())
}

fn fd_write(mut caller: Caller<'_, Host>, fd: u32, iovs: u32, count: u32, out: u32) -> Result<u32> {
    if fd != 1 && fd != 2 {
        return Ok(BADF);
    }
    check_count(count, 1024)?;
    let memory = caller.data().memory();
    let (bytes, host) = memory.data_and_store_mut(&mut caller);
    let mut written = 0;
    for index in 0..count as usize {
        let (ptr, len) = iov(bytes, iovs as usize, index)?;
        host.console.write(region(bytes, ptr, len)?);
        written += len;
    }
    write(bytes, out as usize, &(written as u32).to_le_bytes())?;
    Ok(0)
}

fn fd_read(mut caller: Caller<'_, Host>, fd: u32, iovs: u32, count: u32, out: u32) -> Result<u32> {
    check_count(count, 1024)?;
    let memory = caller.data().memory();
    let (bytes, host) = memory.data_and_store_mut(&mut caller);
    if fd != 0 && (fd != INITRD || host.initrd_pos.is_none()) {
        return Ok(BADF);
    }

    let mut read = 0;
    for index in 0..count as usize {
        let (ptr, len) = iov(bytes, iovs as usize, index)?;
        let dest = region_mut(bytes, ptr, len)?;
        let n = if fd == 0 {
            host.console.read_input(dest)
        } else {
            let pos = host.initrd_pos.as_mut().unwrap();
            let n = dest.len().min(host.initrd.len() - *pos);
            dest[..n].copy_from_slice(&host.initrd[*pos..*pos + n]);
            *pos += n;
            n
        };
        read += n;
        if n < len {
            break;
        }
    }
    write(bytes, out as usize, &(read as u32).to_le_bytes())?;
    Ok(if fd == 0 && read == 0 && count != 0 {
        AGAIN
    } else {
        0
    })
}

#[allow(clippy::too_many_arguments)] // Preview 1 ABI
fn path_open(
    mut caller: Caller<'_, Host>,
    dir: u32,
    _: u32,
    ptr: u32,
    len: u32,
    flags: u32,
    _: u64,
    _: u64,
    _: u32,
    opened: u32,
) -> Result<u32> {
    if dir != ROOT {
        return Ok(BADF);
    }
    if flags & (1 | 8) != 0 {
        // CREAT, TRUNC
        return Ok(ROFS);
    }
    let memory = caller.data().memory();
    let (bytes, host) = memory.data_and_store_mut(&mut caller);
    if !matches!(
        region(bytes, ptr as usize, len as usize)?,
        b"initrd" | b"./initrd" | b"/initrd"
    ) {
        return Ok(NOENT);
    }
    if flags & 2 != 0 {
        return Ok(NOTDIR);
    }
    if host.initrd_pos.is_some() {
        return Ok(BADF);
    }
    write(bytes, opened as usize, &INITRD.to_le_bytes())?;
    host.initrd_pos = Some(0);
    Ok(0)
}

fn clock(host: &Host, id: u32) -> Option<u64> {
    let ns = match id {
        0 => SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        1..=3 => host.started.elapsed().as_nanos(),
        _ => return None,
    };
    Some(ns as u64)
}

#[derive(Clone, Copy)]
enum Subscription {
    Clock { id: u32, deadline: u64 },
    Stdin,
    Ready { errno: u16 },
}

#[derive(Clone, Copy)]
struct Event {
    userdata: [u8; 8],
    tag: u8,
    subscription: Subscription,
}

impl Event {
    fn ready(self, host: &Host) -> Option<(u16, u64)> {
        match self.subscription {
            Subscription::Stdin => {
                let n = host.console.input_len() as u64;
                (n != 0).then_some((0, n))
            }
            Subscription::Clock { id, deadline } => {
                (clock(host, id).unwrap() >= deadline).then_some((0, 0))
            }
            Subscription::Ready { errno } => Some((errno, 0)),
        }
    }
}

fn poll_oneoff(
    mut caller: Caller<'_, Host>,
    inp: u32,
    out: u32,
    count: u32,
    nevents: u32,
) -> Result<u32> {
    if !(1..=2).contains(&count) {
        return Ok(INVAL); // The kernel subscribes to stdin and at most one clock.
    }
    let host = caller.data();
    host.check_stop()?;
    let memory = host.memory();
    let mut events = [None; 2];
    let mut wait = Duration::from_secs(3600);
    let mut stdin = false;
    let mut ready = false;
    for (i, event) in events.iter_mut().take(count as usize).enumerate() {
        let sub = region(memory.data(&caller), inp as usize + 48 * i, 48)?;
        let tag = sub[8];
        let fd_or_clock = u32::from_le_bytes(array(sub, 16)?);
        let subscription = match tag {
            0 => {
                let Some(now) = clock(host, fd_or_clock) else {
                    return Ok(INVAL);
                };
                let timeout = u64::from_le_bytes(array(sub, 24)?);
                let absolute = u16::from_le_bytes(array(sub, 40)?) & 1 != 0;
                let deadline = if absolute {
                    timeout
                } else {
                    now.saturating_add(timeout)
                };
                wait = wait.min(Duration::from_nanos(deadline.saturating_sub(now)));
                Subscription::Clock {
                    id: fd_or_clock,
                    deadline,
                }
            }
            1 if fd_or_clock == 0 => {
                stdin = true;
                Subscription::Stdin
            }
            2 if (1..=2).contains(&fd_or_clock) => Subscription::Ready { errno: 0 },
            1 | 2 => Subscription::Ready { errno: BADF as u16 },
            _ => return Ok(INVAL),
        };
        let info = Event {
            userdata: array(sub, 0)?,
            tag,
            subscription,
        };
        ready |= info.ready(host).is_some();
        *event = Some(info);
    }

    if !ready {
        host.console.wait_for_input(wait, stdin);
        host.check_stop()?;
    }
    deliver_interrupts(&mut caller)?;

    let (bytes, host) = memory.data_and_store_mut(&mut caller);
    let mut written = 0u32;
    for event in events.into_iter().flatten() {
        if let Some((errno, nbytes)) = event.ready(host) {
            let mut record = [0; 32];
            record[..8].copy_from_slice(&event.userdata);
            record[8..10].copy_from_slice(&errno.to_le_bytes());
            record[10] = event.tag;
            record[16..24].copy_from_slice(&nbytes.to_le_bytes());
            write(bytes, out as usize + 32 * written as usize, &record)?;
            written += 1;
        }
    }
    write(bytes, nevents as usize, &written.to_le_bytes())?;
    Ok(0)
}
