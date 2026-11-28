// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::path::PathBuf;

use sha2::{Digest, Sha256};
use std::{env, fs};

fn main() -> wasmtime::Result<()> {
    let mut args = env::args_os().skip(1);
    let target = args.next().expect("missing target triple");
    let wasm = PathBuf::from(args.next().expect("missing kernel path"));
    let output = PathBuf::from(args.next().expect("missing output path"));
    let module = unkernel_android::precompile_kernel(target.to_str().unwrap(), &fs::read(wasm)?)?;
    fs::write(
        output.with_extension("sha256"),
        format!("{:x}\n", Sha256::digest(&module)),
    )?;
    fs::write(output, module)?;
    Ok(())
}
