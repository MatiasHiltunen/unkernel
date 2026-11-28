// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use wasmtime::{Result, ensure, format_err};

pub fn region(bytes: &[u8], offset: usize, len: usize) -> Result<&[u8]> {
    bytes
        .get(offset..offset.saturating_add(len))
        .ok_or_else(|| format_err!("guest address out of bounds at {offset:#x}, length {len}"))
}

pub fn region_mut(bytes: &mut [u8], offset: usize, len: usize) -> Result<&mut [u8]> {
    bytes
        .get_mut(offset..offset.saturating_add(len))
        .ok_or_else(|| format_err!("guest address out of bounds at {offset:#x}, length {len}"))
}

pub fn array<const SIZE: usize>(bytes: &[u8], offset: usize) -> Result<[u8; SIZE]> {
    Ok(region(bytes, offset, SIZE)?.try_into().unwrap())
}

pub fn write(bytes: &mut [u8], offset: usize, value: &[u8]) -> Result<()> {
    region_mut(bytes, offset, value.len())?.copy_from_slice(value);
    Ok(())
}

pub fn iov(bytes: &[u8], offset: usize, index: usize) -> Result<(usize, usize)> {
    let entry = offset + 8 * index;
    let ptr = u32::from_le_bytes(array(bytes, entry)?) as usize;
    let len = u32::from_le_bytes(array(bytes, entry + 4)?) as usize;
    Ok((ptr, len))
}

pub fn check_count(count: u32, max: u32) -> Result<()> {
    ensure!(count <= max, "invalid guest record count: {count}");
    Ok(())
}
