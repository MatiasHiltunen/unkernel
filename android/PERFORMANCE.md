<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 The Unkernel contributors -->

# Android runtime performance

## Memory budget

The APK's single-CPU memory32 kernel supports 128 MiB to 4 GiB. Automatic
samples available system RAM at boot, caps the guest at half of total RAM,
and sets aside Android's low-memory threshold plus a Wasmtime and device
budget. A fixed selection takes effect on the next boot and uses the same
guest disk. [Android memory signals](https://developer.android.com/reference/android/app/ActivityManager.MemoryInfo)

A 4 GiB configuration on a Linux x86‑64 host reported 4,119,948 KiB in
`/proc/meminfo`. In a timed run, writing 2.25 GiB to guest tmpfs took 3.5 s.
BusyBox `wc -c` then took 83 s to count the bytes. Unmount completed in
the same second as the count. Profile guest user-space execution, peak
process RSS, and low-memory behavior on an ARM64 device alongside Rustup
installs and Cargo builds.

More than 4 GiB calls for the upstream unlowered UP kernel, Wasmtime
memory64, and kwemu JIT modules that match that memory and table. Compare
memory32 and memory64 on the same ARM64 device before choosing a default.
Measure cold boot, compilation time, and peak RSS.
[Kernel builds](../.agents/kernel.md#two-builds-wasm64-and-lowered) ·
[Wasmtime memory settings](https://docs.wasmtime.dev/api/wasmtime/struct.Config.html#method.memory_reservation)

## Local disk

The guest uses ext4 on a sparse file in Android app storage. Linux and
Android use `preadv` and `pwritev` for block requests with several buffers,
directly into guest memory. Single buffers use positional file I/O. Guest
flushes still commit the file through `fdatasync`.
[Android vectored I/O](https://android.googlesource.com/platform/bionic/+/HEAD/libc/include/sys/uio.h)

On 2026-11-28, three runs per revision on Linux x86‑64 used the Android
kernel and Alpine assets. The guest wrote 96 MiB, ran `sync`, dropped its
page cache, and read the file. Medians of positional file calls counted in
the host process:

| Calls | Per-buffer I/O | Vectored I/O |
| --- | ---: | ---: |
| Read | 361 | 255 |
| Write | 808 | 772 |
| Total | 1,171 | 1,027 |

The host page cache was warm. On-device measurements should include
`fsync` latency, package installation, free space recovered after deletes,
and storage power use. Sparse extent handling and an opt-in TRIM test are
the next storage experiments.

## AgentFS and snapshots

AgentFS packages file-level state in a SQLite database and offers a Rust
SDK and host mounts. Its Linux FUSE path adds a userspace filesystem
round trip. Turso can use `io_uring` on supported Linux hosts. Android
restricts it for ordinary apps. The block host batches operations through
standard positional I/O.
[AgentFS architecture](https://turso.tech/blog/agentfs-fuse) ·
[Turso I/O](https://github.com/tursodatabase/turso/blob/main/core/io/io_uring.rs) ·
[Android syscall policy](https://security.googleblog.com/2023/06/learnings-from-kctf-vrps-42-linux.html)

Use the ext4 file for package and container workloads. For portable
snapshots, prototype sparse, checksummed chunks of a clean guest disk.
SQLite or Turso can hold a snapshot catalog or sync selected workspaces
through AgentFS. Keep an offline restore path and measure storage and
battery costs before adding sync. Suspend/resume also needs guest RAM,
CPU, and device state.
