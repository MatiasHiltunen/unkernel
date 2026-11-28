# Unkernel for Android

> [!WARNING]
> **Alpha software.** Bugs and crashes can cause guest data loss. Back up important files before upgrading.

Run Alpine Linux or Debian locally on Android with a real Linux kernel compiled to
WebAssembly and a native Rust host powered by Wasmtime. The APK boots offline
into a touch-friendly desktop with a terminal, configurable guest RAM,
persistent disk with backup and restore, shared files, outbound IPv4 networking,
and basic display and audio. Switch distributions in **Settings → Guest → Distribution**.
Run `docker info` in either guest to install and start Docker.

**Android 8.0+ · ARM64 and x86‑64**

[Build and install](android/README.md#build-and-install) ·
[Back up and restore](android/README.md#back-up-and-restore-a-guest-disk) ·
[APK builds](https://github.com/MatiasHiltunen/unkernel/actions/workflows/android.yml) ·
[Roadmap](android/ROADMAP.md)

This Android fork builds on [upstream Unkernel](https://github.com/pithings/unkernel).
[Kernel build](kernel/README.md) · [License](LICENSE)
