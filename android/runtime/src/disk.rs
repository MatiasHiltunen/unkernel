// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::FileExt;
use std::path::Path;

use flate2::read::GzDecoder;
use wasmtime::{Caller, Linker, Result, ensure};

use crate::Host;
use crate::guest_memory::{array, region, region_mut, write};

const EIO: i32 = -5;
const ENODEV: i32 = -19;
const EROFS: i32 = -30;
const EOPNOTSUPP: i32 = -95;
pub(crate) const MAX_DISK_BYTES: u64 = 16 << 30;

pub(crate) fn lock(path: &Path) -> io::Result<File> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.try_lock()
        .map_err(|error| io::Error::other(format!("Cannot lock the guest disk: {error}")))?;
    Ok(lock)
}

pub(crate) fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

pub struct Disk {
    file: File,
    size: u64,
    readonly: bool,
    _lock: Option<File>,
}

impl Disk {
    pub fn alpine(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        ensure!(size > 0 && size % 512 == 0, "invalid Alpine disk size");
        Ok(Self {
            file,
            size,
            readonly: true,
            _lock: None,
        })
    }

    pub fn persistent(path: &Path, template: &[u8]) -> Result<Self> {
        let lock = lock(path)?;
        crate::disk_backup::recover_interrupted_restore(path)?;
        if !path.exists() {
            let partial = path.with_extension("part");
            let result = seed(&partial, template).and_then(|()| {
                fs::rename(&partial, path)?;
                File::open(parent(path))?.sync_all()?;
                Ok(())
            });
            if result.is_err() {
                let _ = fs::remove_file(partial);
            }
            result?;
        }
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let size = file.metadata()?.len();
        ensure!(size > 0 && size % 512 == 0, "invalid persistent disk size");
        Ok(Self {
            file,
            size,
            readonly: false,
            _lock: Some(lock),
        })
    }

    pub fn sync(&self) -> io::Result<()> {
        self.file.sync_data()
    }
}

fn seed(path: &Path, template: &[u8]) -> Result<()> {
    let mut source = GzDecoder::new(template);
    let mut header = [0; 24];
    source.read_exact(&mut header)?;
    ensure!(&header[..8] == b"KWSPARS1", "invalid data disk template");
    let size = u64::from_le_bytes(array(&header, 8)?);
    let block_size = u32::from_le_bytes(array(&header, 16)?) as u64;
    let count = u32::from_le_bytes(array(&header, 20)?);
    ensure!(
        block_size == 4096
            && size % block_size == 0
            && size > 0
            && size <= MAX_DISK_BYTES
            && u64::from(count) <= size / block_size,
        "invalid data disk geometry"
    );

    let mut indices = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let mut word = [0; 8];
        source.read_exact(&mut word)?;
        let index = u64::from_le_bytes(word);
        ensure!(
            index < size / block_size && indices.last().is_none_or(|prev| *prev < index),
            "invalid data disk block index"
        );
        indices.push(index);
    }

    let file = File::create(path)?;
    file.set_len(size)?;
    let mut data = [0; 4096];
    for index in indices {
        source.read_exact(&mut data)?;
        file.write_all_at(&data, index * block_size)?;
    }
    ensure!(
        source.read(&mut [0])? == 0,
        "trailing bytes in data disk template"
    );
    file.sync_all()?;
    Ok(())
}

pub fn link(linker: &mut Linker<Host>) -> Result<()> {
    linker.func_wrap(
        "unkernel",
        "wasm_driver_block_info",
        |mut caller: Caller<'_, Host>, dev: u32, ptr: u64| -> Result<i32> {
            let Some(disk) = caller.data().disks.get(dev as usize) else {
                return Ok(ENODEV);
            };
            let mut info = [0; 16];
            info[..8].copy_from_slice(&disk.size.to_le_bytes());
            let flags = if disk.readonly { 1u32 } else { 2u32 }; // F_RO / F_FLUSH
            info[8..12].copy_from_slice(&flags.to_le_bytes());
            info[12..].copy_from_slice(&512u32.to_le_bytes());
            let mem = caller.data().memory();
            write(mem.data_mut(&mut caller), ptr as usize, &info)?;
            Ok(0)
        },
    )?;
    linker.func_wrap("unkernel", "wasm_driver_block_submit", submit)?;
    linker.func_wrap("unkernel", "wasm_driver_block_reap", || 0i64)?;
    Ok(())
}

// kwblk owns the request and its pinned segments until this call returns.
// Local pread/pwrite completes synchronously and needs no completion IRQ.
fn submit(mut caller: Caller<'_, Host>, ptr: u64) -> Result<i32> {
    let memory = caller.data().memory();
    let (bytes, host) = memory.data_and_store_mut(&mut caller);
    let ptr = ptr as usize;
    let request = region(bytes, ptr, 32)?;
    let dev = u32::from_le_bytes(array(request, 0)?) as usize;
    let op = u32::from_le_bytes(array(request, 4)?);
    let sector = u64::from_le_bytes(array(request, 8)?);
    let len = u64::from_le_bytes(array(request, 16)?);
    let count = u32::from_le_bytes(array(request, 24)?) as usize;
    let Some(disk) = host.disks.get(dev) else {
        return Ok(ENODEV);
    };
    if op == 2 {
        return Ok(if disk.readonly || disk.sync().is_ok() {
            0
        } else {
            EIO
        });
    }
    if op > 1 {
        return Ok(EOPNOTSUPP);
    }
    if op == 1 && disk.readonly {
        return Ok(EROFS);
    }

    let Some(mut offset) = sector.checked_mul(512) else {
        return Ok(EIO);
    };
    let Some(end) = offset.checked_add(len).filter(|&end| end <= disk.size) else {
        return Ok(EIO);
    };
    if count > 256 {
        return Ok(EIO);
    }
    for index in 0..count {
        let addr = ptr + 32 + index * 16;
        let start = u64::from_le_bytes(array(bytes, addr)?) as usize;
        let len = u64::from_le_bytes(array(bytes, addr + 8)?);
        let Some(next) = offset.checked_add(len).filter(|&next| next <= end) else {
            return Ok(EIO);
        };
        let data = region_mut(bytes, start, len as usize)?;
        let result = if op == 0 {
            disk.file.read_exact_at(data, offset)
        } else {
            disk.file.write_all_at(data, offset)
        };
        if result.is_err() {
            return Ok(EIO);
        }
        offset = next;
    }
    Ok(if offset == end { 0 } else { EIO })
}
