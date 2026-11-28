<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 The Unkernel contributors -->

# Android roadmap

## 1. Ship maintainer-signed upgrades

Provision the release key in the `android-release` GitHub Actions environment
and adopt a stable release package ID. Use the Android APK workflow to build
both ABIs and sign the release. For older installations, validate the
documented disk migration path on Android Files. Verify that upgrading
in place and restoring a backup preserve a home file and an installed Alpine
package. [Signing and disk migration](README.md#back-up-and-restore-a-guest-disk)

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
