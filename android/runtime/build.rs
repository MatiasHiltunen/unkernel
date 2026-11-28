// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let output = env::var_os("OUT_DIR").unwrap();
    let modules = [
        "net", "output", "vsock", "9p", "fs", "mounts", "tty", "memfs",
    ];
    for module in modules {
        println!(
            "cargo:rerun-if-changed={}",
            root.join(format!("js/core/{module}.ts")).display()
        );
    }
    println!("cargo:rerun-if-changed=host/transpile.mjs");
    let status = Command::new("node")
        .arg("--disable-warning=ExperimentalWarning")
        .arg("host/transpile.mjs")
        .arg(root)
        .arg(output)
        .args(modules)
        .status()
        .expect("the Android host build requires Node.js 24");
    assert!(
        status.success(),
        "could not prepare Unkernel's device protocols"
    );
}
