// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::fs::{self, OpenOptions};
use std::io;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use unkernel_android::{backup_disk, restore_disk};

const BLOCK: usize = 4096;

#[test]
fn restores_the_disk_and_keeps_it_on_failure() {
    let work = Work::new();
    let disk = work.0.join("kwdata.ext4");
    let original = image(0x55);
    let replacement = image(0x22);
    fs::write(&disk, &replacement).unwrap();
    let mut archive = Vec::new();
    backup_disk(&disk, &mut archive, |_, _| Ok(())).unwrap();
    fs::write(&disk, &original).unwrap();

    let truncated = &archive[..archive.len() - 8];
    assert!(restore_disk(&disk, truncated, |_, _| Ok(())).is_err());
    assert_eq!(fs::read(&disk).unwrap(), original);
    assert!(!disk.with_extension("restoring").exists());

    for errno in [libc::EINTR, libc::ENOSPC] {
        let result = restore_disk(&disk, archive.as_slice(), |done, _| {
            if done == 0 {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(errno))
            }
        });
        assert_eq!(result.unwrap_err().raw_os_error(), Some(errno));
        assert_eq!(fs::read(&disk).unwrap(), original);
        assert!(!disk.with_extension("restoring").exists());
    }

    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(disk.with_extension("lock"))
        .unwrap();
    lock.try_lock().unwrap();
    assert!(restore_disk(&disk, archive.as_slice(), |_, _| Ok(())).is_err());
    assert!(backup_disk(&disk, io::sink(), |_, _| Ok(())).is_err());
    drop(lock);

    restore_disk(&disk, archive.as_slice(), |_, _| Ok(())).unwrap();
    assert_eq!(fs::read(&disk).unwrap(), replacement);
    assert!(!disk.with_extension("before-restore").exists());

    let empty = work.0.join("new.ext4");
    restore_disk(&empty, archive.as_slice(), |_, _| Ok(())).unwrap();
    assert_eq!(fs::read(empty).unwrap(), replacement);
}

#[test]
fn refuses_a_disk_that_needs_recovery() {
    let work = Work::new();
    let disk = work.0.join("kwdata.ext4");
    let mut dirty = image(1);
    dirty[1024 + 0x60] |= 4; // Journal has pending recovery.
    fs::write(&disk, dirty).unwrap();
    let mut archive = Vec::new();
    let error = backup_disk(&disk, &mut archive, |_, _| Ok(())).unwrap_err();
    assert!(error.to_string().contains("clean shutdown"));
    assert!(archive.is_empty());
}

#[test]
fn recovers_after_an_interrupted_disk_replacement() {
    let work = Work::new();
    let disk = work.0.join("kwdata.ext4");
    let previous = disk.with_extension("before-restore");
    let staged = disk.with_extension("restoring");
    let original = image(0x55);
    let replacement = image(0x22);

    fs::write(&previous, &original).unwrap();
    fs::write(&staged, &replacement).unwrap();
    backup_disk(&disk, io::sink(), |_, _| Ok(())).unwrap();
    assert_eq!(fs::read(&disk).unwrap(), original);
    assert!(!previous.exists());
    assert!(!staged.exists());

    fs::write(&previous, &original).unwrap();
    fs::write(&disk, &replacement).unwrap();
    backup_disk(&disk, io::sink(), |_, _| Ok(())).unwrap();
    assert_eq!(fs::read(&disk).unwrap(), replacement);
    assert!(!previous.exists());
}

fn image(marker: u8) -> Vec<u8> {
    let mut data = vec![0; BLOCK * 16];
    let sb = &mut data[1024..2048];
    sb[4..8].copy_from_slice(&16u32.to_le_bytes());
    sb[0x18..0x1c].copy_from_slice(&2u32.to_le_bytes()); // 4 KiB blocks.
    sb[0x38..0x3a].copy_from_slice(&0xef53u16.to_le_bytes());
    sb[0x3a..0x3c].copy_from_slice(&1u16.to_le_bytes()); // Clean.
    data[12 * BLOCK] = marker;
    data
}

struct Work(PathBuf);

impl Work {
    fn new() -> Self {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("unkernel-backup-{}-{time}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
