<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 The Unkernel contributors -->

# Unkernel for Android

The app boots Alpine Linux and Debian on Android 8.0 or later. It ships the
kernel and both read-only images in the APK, so boot works offline. It runs the
single-CPU kernel with 128 MiB to 4 GiB of guest RAM.

## Use the guest

- **Distribution.** Alpine is the initial guest. Open **Settings → Guest → Distribution**,
  choose **Debian** or **Alpine Linux**, and tap **Switch and restart**. The app
  asks the running guest to power off, then boots the selected image. Each
  distribution keeps its own home directory, packages and Docker images on the same disk.
- **Desktop.** Use the Dock or search for an app in Launchpad. Phones show one
  window at a time. On wider screens, drag windows by their title bars or use
  their maximize controls. Choose a wallpaper in **Settings → Desktop**.
- **Terminal.** Tap the console to open the keyboard. The scrollable key bar
  has Ctrl, Esc, Tab, arrows and shell shortcuts. Run `poweroff` for a clean
  shutdown. **Control Center → Stop** stops the VM immediately.
- **Guest memory.** The top bar shows the current allocation. Automatic uses
  Android's available RAM at boot and leaves room for Android and Wasmtime.
  Change the allocation in **Settings → Guest → Guest memory**, run `poweroff`,
  and tap **Start** in Control Center. Changing the allocation keeps the guest's
  disk. Prefer Automatic when sharing RAM with other apps.
- **Network.** Both guests configure `eth0` using DHCP. Outbound IPv4 TCP and UDP
  use Android's network connection, and name lookups use Android's DNS
  resolver. For example, run `sudo apk update` to check the Alpine repositories.
- **Files.** The guest's persistent ext4 disk stores changes across boots.
  For file transfers, open **Shared files** from Launchpad or select the app's
  name in Android Files. The same folder is mounted read/write at
  `/mnt/android` in either distribution. Copy ordinary files and folders through it.
- **Display and sound.** Select **Display** in the Dock to see a
  program using `/dev/fb0`. Touch acts as an absolute pointer. A physical
  keyboard sends evdev events while the display is focused. Guest ALSA and
  OSS playback use Android audio output.

For Rustup, boot Alpine with at least 768 MiB of guest RAM. In Alpine, run
`sudo apk add build-base` before using the toolchain. This installs the
`libgcc` runtime and the system linker that Cargo uses for native builds.

Use TCP or UDP to check hosts beyond the guest's virtual gateway. IPv6 and
inbound port forwarding remain unavailable. Display apps use a software
framebuffer. GPU acceleration and VM snapshots are still unavailable.

## Back up and restore a guest disk

Run `poweroff` in the guest, then open **Settings → Guest → Back up disk**.
Save the `.ext4.gz` archive using Android Files. The archive includes home
files and installed packages for both distributions.
Use **Shared files** in Launchpad to copy `/mnt/android` through Android Files.

With the guest stopped, open **Settings → Guest → Restore disk**, select the archive,
and confirm the replacement. Restore verifies the gzip stream and ext4
superblock and geometry before installing a sparse image in the app's private
storage. It needs enough free space to stage the imported disk beside the
current one. **Control Center → Cancel** stops the transfer before the
replacement is committed.

For older debuggable APKs, run `poweroff` in the original app and export the
guest disk with ADB. Use `dev.unkernel.android.preview` for the Preview app.
The resulting archive can be restored using **Settings → Guest → Restore disk**.

```bash
set -e -o pipefail
backup_dir="$(mktemp -d)"
archive="$backup_dir/Unkernel-disk.ext4.gz"
adb exec-out run-as dev.unkernel.android cat files/kwdata.ext4 | gzip -1 > "$archive"
gzip -t "$archive"
adb push "$archive" /sdcard/Download/
```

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
images. To try local builds, pass `-PkernelWasm=/path/to/unkernel.wasm`,
`-PalpineImage=/path/to/alpine.erofs` or `-PdebianImage=/path/to/debian.erofs`.
Use a memory32 UP bundle with its initramfs, command line and data disk
template intact.

Gradle uses the Android kernel profile, including cgroup device BPF, IPv4 bridge
networking and the Alpine Docker launcher. To rebuild the packaged kernel after
changing its configuration or the guest launcher, install the tools from the
[kernel build guide](../kernel/README.md) and run this from the repo root.

```sh
kernel/build.sh android
gzip -n -9 -c vendor/build/bundle/unkernel-android.wasm > android/kernel/unkernel-android.wasm.gz
```

Use the same debug keystore to update an installed build. Build with
`-PsideBySide=true` to install **Unkernel Preview** next to **Unkernel**.
Each app has its own guest disk and shared folder. To move files between
them, copy through the two folders in Android Files.

### Run Docker

With a network connection, run the following in Terminal. The first command
installs and starts the guest's Docker Engine. Run the build in the directory
that contains your Dockerfile.

```sh
docker info
docker build .
```

Alpine installs Buildx and uses Docker's IPv4 bridge. Debian installs Docker
and crun and shares the guest network with containers by default. On Android,
the Debian terminal and shared files become available while services start.
The Android host keeps its shared-folder mount pending until the guest is ready.
Boot and the first Docker command share one startup lock. The launcher waits
for containerd's listening socket and Docker's HTTP API before running the
command. Switching guests can interrupt a cold startup. Images persist in `/data/distros/alpine/docker`
and `/data/distros/debian/docker` respectively. Docker honors a custom
`/etc/docker/daemon.json` in either guest.

### Sign a release

Use a maintainer-controlled keystore. Set `UNKERNEL_ANDROID_KEYSTORE` to its
absolute path and provide `UNKERNEL_ANDROID_STORE_PASSWORD`,
`UNKERNEL_ANDROID_KEY_ALIAS`, and `UNKERNEL_ANDROID_KEY_PASSWORD` through
your environment. From `android/`, run `./gradlew :app:assembleRelease`.
Keep the release package ID and signing key for subsequent updates and
increase the version code for each release.

The [Android APK workflow](../.github/workflows/android.yml) builds both ABIs
and runs the backup tests. For a maintainer-signed artifact, configure the
`android-release` GitHub Actions environment with the three signing secrets
above and `UNKERNEL_ANDROID_KEYSTORE_BASE64` containing the encoded
keystore. Run **Android APK** from `main` with **sign** enabled. The signing
job receives the built APK and publishes an artifact for review.

## Check the guest boot on a Linux or macOS host

```sh
python3 prepare-assets.py build/smoke-assets --cache build/downloads
cargo test --release --locked --manifest-path runtime/Cargo.toml --test disk_backup
UNKERNEL_ANDROID_ASSETS="$PWD/build/smoke-assets" \
  cargo test --release --locked --manifest-path runtime/Cargo.toml \
    --test alpine --test services -- --ignored
```

The smoke tests check the console, AArch64 user space, clean power-off,
guest RAM selection, file persistence across RAM changes and disk restore,
DHCP, DNS, TCP, UDP, shared files, framebuffer output, pointer input and
PCM playback. The `services` test uses local host sockets.

## Roadmap

[Runtime performance](PERFORMANCE.md) covers measurements, memory64,
and filesystem and snapshot proposals.

See the [Android roadmap](ROADMAP.md) for planned improvements and release checks.
