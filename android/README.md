<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 The Unkernel contributors -->

# Unkernel for Android

The app boots Alpine Linux to a native, interactive terminal on Android 8.0
or later. It ships the kernel and read-only Alpine image in the APK, so boot
works offline. Changes go to a sparse ext4 image in the app's private files.
Tap the terminal to open the keyboard. The key bar provides Ctrl, Esc, Tab
and the arrow keys. Use `poweroff` in the shell for a clean guest shutdown.
The toolbar's **Stop** button stops the VM immediately.

The Rust host cross-compiles Wasmtime and Cranelift for ARM64 and x86-64.
Binaryen Asyncify lets Wasmtime park and resume Linux tasks, with saved
stacks kept outside guest RAM. The host supplies WASI boot I/O, clocks and
randomness, the console, local block devices and kwemu's hot-code JIT.
The build precompiles the kernel for each packaged ABI so the first launch
can load native code directly. Wasmtime caches the hot guest code in
Android's app cache.

This app runs the single-CPU kernel with 128 MiB of guest RAM. Networking,
graphical guest devices, audio, vsock and snapshots are outside the Android
terminal app's current scope.

## Build and install

Use a Linux or macOS host with JDK 17 or later, Python 3.11 or later, Rust
1.95 or later, Android SDK 35 and NDK r28c (`28.2.13676358`). Set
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

## Check the guest boot on a Linux or macOS host

```sh
python3 prepare-assets.py build/smoke-assets --cache build/downloads
UNKERNEL_ANDROID_ASSETS="$PWD/build/smoke-assets" \
  cargo test --release --locked --manifest-path runtime/Cargo.toml --test alpine -- --ignored
```

The smoke test boots Alpine twice. It checks terminal size, AArch64 user
space, a process pipeline, clean power-off and persistence across boots.
