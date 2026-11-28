// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

use flate2::{Compression, read::MultiGzDecoder, write::GzEncoder};

use crate::disk::{MAX_DISK_BYTES, lock, parent};

const BLOCK: usize = 4096;
const BUFFER: usize = 1024 * 1024;

/// Export a clean, stopped guest disk as a gzip-compressed ext4 image.
pub fn backup_disk(
    path: &Path,
    output: impl Write,
    mut advance: impl FnMut(u64, u64) -> io::Result<()>,
) -> io::Result<()> {
    let _lock = lock(path)?;
    recover_interrupted_restore(path)?;
    let mut disk = File::open(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            io::Error::new(
                error.kind(),
                "Start the guest and run poweroff to create a guest disk",
            )
        } else {
            error
        }
    })?;
    let size = disk.metadata()?.len();
    let mut prefix = [0; BLOCK];
    disk.read_exact_at(&mut prefix, 0)?;
    check_length(ext4_size(&prefix)?, size)?;

    let mut encoder = GzEncoder::new(output, Compression::fast());
    let mut bytes = vec![0; BUFFER];
    let mut offset = 0;
    while offset < size {
        advance(offset, size)?;
        let count = (size - offset).min(BUFFER as u64) as usize;
        disk.read_exact(&mut bytes[..count])?;
        encoder.write_all(&bytes[..count])?;
        offset += count as u64;
    }
    advance(offset, size)?;
    encoder.finish()?.flush()
}

/// Validate a gzip-compressed ext4 image and replace the stopped guest disk.
pub fn restore_disk(
    path: &Path,
    input: impl Read,
    mut advance: impl FnMut(u64, u64) -> io::Result<()>,
) -> io::Result<()> {
    let _lock = lock(path)?;
    recover_interrupted_restore(path)?;
    advance(0, 0)?;
    let mut decoder = MultiGzDecoder::new(input);
    let mut prefix = [0; BLOCK];
    decoder.read_exact(&mut prefix)?;
    let filesystem_size = ext4_size(&prefix)?;

    let directory = File::open(parent(path))?;
    let staged_path = path.with_extension("restoring");
    let result = (|| {
        let staged = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staged_path)?;
        staged.write_all_at(&prefix, 0)?;
        let mut offset = BLOCK as u64;
        let mut bytes = Vec::with_capacity(BUFFER);
        loop {
            advance(offset, 0)?;
            bytes.clear();
            // Reading to EOF also checks the gzip footer and rejects trailing
            // data that is not part of a valid gzip stream.
            (&mut decoder).take(BUFFER as u64).read_to_end(&mut bytes)?;
            if bytes.is_empty() {
                break;
            }
            let end = offset + bytes.len() as u64;
            if end > MAX_DISK_BYTES {
                return Err(invalid("Guest disk images are limited to 16 GiB"));
            }
            write_sparse(&staged, offset, &bytes)?;
            offset = end;
        }
        check_length(filesystem_size, offset)?;
        staged.set_len(offset)?;
        staged.sync_all()?;
        advance(offset, 0)?;
        replace_disk(path, &staged_path, &directory)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staged_path);
    }
    result
}

fn write_sparse(file: &File, offset: u64, bytes: &[u8]) -> io::Result<()> {
    let mut start = 0;
    for (index, block) in bytes.chunks(BLOCK).enumerate() {
        let end = index * BLOCK;
        if block.iter().all(|&byte| byte == 0) {
            if start < end {
                file.write_all_at(&bytes[start..end], offset + start as u64)?;
            }
            start = end + block.len();
        }
    }
    if start < bytes.len() {
        file.write_all_at(&bytes[start..], offset + start as u64)?;
    }
    Ok(())
}

fn remove_staging(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

// Only call while holding the guest disk lock. If a restore stopped between
// the two renames, move the original disk back before opening or seeding it.
pub(crate) fn recover_interrupted_restore(path: &Path) -> io::Result<()> {
    let previous = path.with_extension("before-restore");
    if previous.try_exists()? {
        let directory = File::open(parent(path))?;
        if path.try_exists()? {
            // The new disk was fully written before it was renamed into place.
            directory.sync_all()?;
            remove_staging(&previous)?;
        } else {
            fs::rename(&previous, path)?;
            directory.sync_all()?;
        }
    }
    remove_staging(&path.with_extension("restoring"))
}

fn replace_disk(path: &Path, staged: &Path, directory: &File) -> io::Result<()> {
    // Android app storage restricts hard links. Keep the old sparse disk
    // under a recovery name until the replacement is durable.
    let previous = path.with_extension("before-restore");
    let had_disk = match fs::rename(path, &previous) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    let commit = (|| {
        if had_disk {
            directory.sync_all()?;
        }
        fs::rename(staged, path)?;
        directory.sync_all()
    })();
    if let Err(error) = commit {
        let rollback = if had_disk {
            fs::rename(&previous, path)
        } else {
            remove_staging(path)
        };
        if let Err(rollback) = rollback {
            return Err(io::Error::other(format!(
                "Could not sync or roll back the restored disk: {error}. Rollback: {rollback}"
            )));
        }
        let _ = directory.sync_all();
        return Err(error);
    }
    let _ = remove_staging(&previous);
    Ok(())
}

fn check_length(filesystem_size: u64, bytes: u64) -> io::Result<()> {
    if bytes < filesystem_size || bytes > MAX_DISK_BYTES || bytes % 512 != 0 {
        return Err(invalid(
            "The disk image length does not match its ext4 geometry",
        ));
    }
    Ok(())
}

fn ext4_size(prefix: &[u8; BLOCK]) -> io::Result<u64> {
    let superblock = &prefix[1024..2048];
    let le16 = |offset| u16::from_le_bytes(superblock[offset..offset + 2].try_into().unwrap());
    let le32 = |offset| u32::from_le_bytes(superblock[offset..offset + 4].try_into().unwrap());
    let incompat = le32(0x60);
    let log_block_size = le32(0x18);
    if le16(0x38) != 0xef53 || log_block_size > 2 || incompat & 0x8 != 0 {
        return Err(invalid("Select a gzip-compressed ext4 guest disk"));
    }
    if le16(0x3a) != 1 || incompat & 0x4 != 0 {
        return Err(invalid(
            "The ext4 disk needs a clean shutdown. Boot the guest and run poweroff before exporting it.",
        ));
    }
    // METADATA_CSUM uses CRC32C with an initial value of all ones.
    if le32(0x64) & 0x400 != 0 {
        let mut crc = u32::MAX;
        for &byte in &superblock[..0x3fc] {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0x82f63b78 & 0u32.wrapping_sub(crc & 1));
            }
        }
        if crc != le32(0x3fc) {
            return Err(invalid("The ext4 superblock checksum does not match"));
        }
    }

    let low = u64::from(le32(0x04));
    let high = if incompat & 0x80 != 0 {
        u64::from(le32(0x150))
    } else {
        0
    };
    ((high << 32) | low)
        .checked_mul(1024 << log_block_size)
        .filter(|&size| (BLOCK as u64..=MAX_DISK_BYTES).contains(&size))
        .ok_or_else(|| invalid("Invalid ext4 disk size"))
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
