<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 The Unkernel contributors -->

# Unkernel for Android

The Android host is distributed under GPL-3.0. Its original code is available
under GPL-2.0-or-later in the Android directory of the source repository.

- [Android host source and build instructions](https://github.com/MatiasHiltunen/unkernel/tree/main/android).
- [Unkernel web desktop](https://github.com/pithings/unkernel/tree/main/web).
  The desktop glyphs and color palette are adapted from Pooya Parsa's MIT-licensed
  web UI. The build includes the original MIT license.
- [Geist and Geist Mono 1.5.1](https://github.com/vercel/geist-font).
  Copyright Vercel. SIL Open Font License 1.1, reproduced in Geist.txt.
- [Wasmtime and Cranelift 48.0.10](https://github.com/bytecodealliance/wasmtime/tree/v48.0.10).
  Copyright the Wasmtime contributors. Apache-2.0 with the LLVM exception.
  The Rust dependency versions are in `android/runtime/Cargo.lock`.
- [Termux terminal emulator and renderer v0.118.3](https://github.com/termux/termux-app/tree/v0.118.3).
  Copyright the Termux contributors and the Android Terminal Emulator
  contributors. GPL-3.0-only and Apache-2.0. The Apache 2.0 text is also
  reproduced in the Wasmtime license file.
- [rquickjs 0.14.0](https://github.com/DelSkayn/rquickjs) and
  [QuickJS-NG](https://github.com/quickjs-ng/quickjs). MIT. Both license texts
  are included in this directory.
- [Web Streams Polyfill 4.2.0](https://github.com/MattiasBuelens/web-streams-polyfill/tree/v4.2.0).
  MIT. The build includes its license from the pinned npm archive.
- [Tokio](https://github.com/tokio-rs/tokio) and
  [cap-std](https://github.com/bytecodealliance/cap-std). Tokio uses the MIT
  license. cap-std is used under Apache-2.0 with the LLVM exception, reproduced
  in the Wasmtime license file.
- The GPL-2.0-only Linux kernel and BusyBox are bundled as guest assets.
  This fork supplies the [Android kernel build and patches](../../kernel/README.md)
  and [Android guest files](../guest).
- The Alpine and Debian images come from the [pinned upstream release](https://github.com/pithings/unkernel/releases/tag/v0.2.0-261127-3b71fa5).
  Its [source tree](https://github.com/pithings/unkernel/tree/v0.2.0-261127-3b71fa5)
  contains the guest image recipes and notices.
