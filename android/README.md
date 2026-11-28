<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 The Unkernel contributors -->

# Unkernel for Android

The app boots Alpine Linux on Android 8.0 or later. It ships the kernel and
read-only Alpine image in the APK, so boot works offline. It runs the
single-CPU kernel with 128 MiB to 2 GiB of guest RAM.

## Use the guest

- **Terminal.** Tap the terminal to open the keyboard. The key bar provides
  Ctrl, Esc, Tab and the arrows. Run `poweroff` for a clean shutdown. The
  toolbar's **Stop** button stops the VM immediately.
- **Guest memory.** The toolbar shows the current allocation. By default the
  app picks a size based on Android's available RAM at boot. To choose a size,
  open **Guest memory** from the toolbar menu, run `poweroff`, and tap
  **Start**. Changing the allocation keeps the guest's disk.
- **Network.** Alpine configures `eth0` using DHCP. Outbound IPv4 TCP and UDP
  use Android's network connection, and name lookups use Android's DNS
  resolver. For example, run `sudo apk update` to check the Alpine repositories.
- **Files.** The guest's persistent ext4 disk stores changes across boots.
  For file transfers, open **Shared files** from the toolbar menu or select
  the app's name in Android Files. The same folder is mounted read/write at
  `/mnt/android` in Alpine. Copy ordinary files and folders through it.
- **Display and sound.** Select **Display** from the toolbar menu to see a
  program using `/dev/fb0`. Touch acts as an absolute pointer. A physical
  keyboard sends evdev events while the display is focused. Guest ALSA and
  OSS playback use Android audio output.

For Rustup, boot Alpine with at least 768 MiB of guest RAM. In Alpine, run
`sudo apk add build-base` before using the toolchain. This installs the
`libgcc` runtime and the system linker that Cargo uses for native builds.

Use TCP or UDP to check hosts beyond the guest's virtual gateway. IPv6 and
inbound port forwarding remain unavailable. Display apps use a software
framebuffer. GPU acceleration and VM snapshots are still unavailable.

## Runtime

The Rust host cross-compiles Wasmtime and Cranelift for ARM64 and x86-64.
Binaryen Asyncify lets Wasmtime park and resume Linux tasks, with saved
stacks kept outside guest RAM. The host supplies WASI boot I/O, clocks and
randomness, the console, local block devices and kwemu's hot-code JIT.
The build precompiles the kernel for each packaged ABI so the first launch
can load native code directly. Wasmtime caches the hot guest code in
Android's app cache.

The guest uses Unkernel's Ethernet and vsock protocol code in an embedded
QuickJS context. Android sockets carry network traffic. The shared folder
uses a 9P export over vsock. Android apps can access the export through the
system document picker.

## Build and install

Use a Linux or macOS host with JDK 17 or later, Python 3.11 or later, Node.js
24 or later, Rust 1.95 or later, Android SDK 35 and NDK r28c (`28.2.13676358`). Set
`ANDROID_HOME` to the SDK path or set `sdk.dir` in `android/local.properties`.
On macOS, set `WASM_OPT` to the Binaryen 133 `wasm-opt` executable. The
Linux build downloads it automatically.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cd android
./gradlew :app:assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

You can build a single ABI with `-PandroidAbis=arm64-v8a` or
`-PandroidAbis=x86_64`. The build checks the SHA-256 of the default release
assets. To try a local guest build, pass
`-PkernelWasm=/path/to/unkernel.wasm -PalpineImage=/path/to/alpine.erofs`.
Use a memory32 UP bundle with its initramfs, command line and data disk
template intact.

Use the same debug keystore to update an installed build. Build with
`-PsideBySide=true` to install **Unkernel Preview** next to **Unkernel**.
Each app has its own guest disk and shared folder. To move files between
them, copy through the two folders in Android Files.

## Check the guest boot on a Linux or macOS host

```sh
python3 prepare-assets.py build/smoke-assets --cache build/downloads
UNKERNEL_ANDROID_ASSETS="$PWD/build/smoke-assets" \
  cargo test --release --locked --manifest-path runtime/Cargo.toml \
    --test alpine --test services -- --ignored
```

The smoke tests check the console, AArch64 user space, clean power-off,
guest RAM selection, disk persistence across RAM changes, DHCP, DNS, TCP,
UDP, shared files, framebuffer output, pointer input and PCM playback. The
`services` test uses local host sockets.

## Roadmap

See the [Android roadmap](ROADMAP.md) for planned improvements and release checks.
