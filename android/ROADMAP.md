<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 The Unkernel contributors -->

# Android roadmap

## 1. Preserve guest data across upgrades

Use a stable Android package ID and a maintainer-controlled signing key for
release builds. Build both ABIs from the same source in CI and keep the signing
key outside the repository. [Android app signing](https://developer.android.com/studio/publish/app-signing)

Add backup and restore for the sparse ext4 guest disk through Android's
document picker. Require a clean guest shutdown, take the existing disk lock,
and validate a staged import before replacing the active image. Document a
migration path from earlier debug and preview builds, including `adb run-as`
for exporting the full disk from debuggable builds.
[Android document picker](https://developer.android.com/training/data-storage/shared/documents-files)

Verify that an in-place update and a backup round trip preserve a home file
and an installed Alpine package. Test cancellation, a truncated backup, and
insufficient storage with the existing disk intact.

## 2. Verify the Android app end to end

Add an x86-64 emulator smoke test and an ARM64 device release check. Record
Android launch, guest readiness, and test results, with bounded timeouts and
both `logcat` and guest console output available on failure. Keep the host
Alpine smoke tests for fast feedback.

Exercise the **Guest memory** picker, restart Alpine, and check
`/proc/meminfo` and a file created before the restart. Verify Android Files
sharing, DNS and TCP in the same suite. Use a pinned Rustup install and Cargo
build as a release check for the workflow that exposed the RAM limit.

## 3. Improve storage and memory for builds

Show free space inside the guest alongside available Android storage. Let
users grow the sparse data disk after a clean shutdown, under the disk lock.
Reuse the guest's existing `kwbox growfs` path on the next boot.
[Data disk behavior](../.agents/data-disk.md)

Test growth from 4 GiB to 8 GiB while preserving files and packages. Measure
wall time and peak Android process memory for Rustup and Cargo on ARM64.
Use the measurements to prioritize memory diagnostics, storage I/O, and a
zram trial for devices with low RAM.

## 4. Reach guest development servers

Add opt-in TCP forwarding from Android loopback to a guest port using the
SDK's `connectGuest()` over the existing vsock bridge. Report a host port
conflict in the app and close the listener when the VM stops.
[Guest TCP relay](../js/core/tty.ts)

Verify that an Android client can load a guest HTTP server and that the
listener closes on guest shutdown.

## Later

Evaluate IPv6 after the forwarding test is in place. Scope GPU acceleration
and VM snapshots as separate projects once the upgrade path and Android
release checks are reliable.
