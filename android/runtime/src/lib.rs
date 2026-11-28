// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

mod console;
mod disk;
mod disk_backup;
mod guest_memory;
mod jit;
#[cfg(target_os = "android")]
mod jni;
mod media;
mod schedule;
mod services;
mod wasi;

use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use wasmparser::{Parser, Payload};
use wasmtime::{
    Cache, CacheConfig, Caller, Config, Engine, ExternType, Linker, Memory, MemoryType, Module,
    Result, Store, Val, WasmBacktrace, ensure, format_err,
};

pub use console::Console;
use disk::Disk;
pub use disk_backup::{backup_disk, restore_disk};
use guest_memory::{array, region_mut, write};
use jit::Jit;
use schedule::Scheduler;
pub use services::Options as GuestServices;

#[derive(Debug)]
enum Exit {
    Guest(i32),
    Stopped,
}

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Guest(code) => write!(f, "guest exited with status {code}"),
            Self::Stopped => f.write_str("guest stopped"),
        }
    }
}

impl std::error::Error for Exit {}

pub const STOPPED: i32 = 130;
const MAX_MEMORY_MIB: u32 = 4096;

pub struct BootOptions<'a> {
    pub memory_mib: u32,
    pub services: Option<GuestServices<'a>>,
}

impl Default for BootOptions<'_> {
    fn default() -> Self {
        Self {
            memory_mib: 128,
            services: None,
        }
    }
}

struct Host {
    console: Arc<Console>,
    memory: Option<Memory>,
    irq_address: Option<usize>,
    started: Instant,
    args: [Vec<u8>; 2],
    initrd: Vec<u8>,
    initrd_pos: Option<usize>,
    disks: [Disk; 2],
    scheduler: Scheduler,
    jit: Jit,
    devices: Option<services::Devices>,
    framebuffer: Option<media::Framebuffer>,
}

impl Host {
    fn memory(&self) -> Memory {
        self.memory
            .expect("guest memory installed before instantiation")
    }

    fn check_stop(&self) -> Result<()> {
        if self.console.stopped() {
            return Err(wasmtime::Error::new(Exit::Stopped));
        }
        Ok(())
    }
}

fn deliver_interrupts(caller: &mut Caller<'_, Host>) -> Result<()> {
    media::capture(caller)?;
    let Some(address) = caller.data().irq_address else {
        return Ok(());
    };
    let irqs = caller.data().console.take_interrupts();
    if irqs != 0 {
        let memory = caller.data().memory();
        let bytes = memory.data_mut(caller);
        let pending = u32::from_le_bytes(array(bytes, address)?) | irqs;
        write(bytes, address, &pending.to_le_bytes())?;
    }
    Ok(())
}

#[derive(Default)]
struct BootSections<'a> {
    initrd: &'a [u8],
    command: &'a str,
    disk: &'a [u8],
}

impl<'a> BootSections<'a> {
    fn read(wasm: &'a [u8]) -> Result<Self> {
        let mut boot = Self::default();
        for payload in Parser::new(0).parse_all(wasm) {
            if let Payload::CustomSection(section) = payload.map_err(|e| format_err!("{e}"))? {
                match section.name() {
                    "unkernel.initrd" => boot.initrd = section.data(),
                    "unkernel.cmdline" => {
                        boot.command =
                            std::str::from_utf8(section.data()).map_err(|e| format_err!("{e}"))?;
                    }
                    "unkernel.datadisk" => boot.disk = section.data(),
                    _ => {}
                }
            }
        }
        ensure!(
            !boot.initrd.is_empty() && !boot.disk.is_empty() && !boot.command.is_empty(),
            "kernel bundle needs the initramfs, command line and data disk template"
        );
        Ok(boot)
    }
}

fn kernel_config() -> Config {
    let mut config = Config::new();
    config
        .wasm_multi_memory(true)
        .max_wasm_stack(512 * 1024)
        .cranelift_opt_level(wasmtime::OptLevel::SpeedAndSize);
    config
}

#[cfg(feature = "precompile")]
pub fn precompile_kernel(target: &str, wasm: &[u8]) -> Result<Vec<u8>> {
    let mut config = kernel_config();
    config.target(target)?;
    Engine::new(&config)?.precompile_module(wasm)
}

/// Boot the Android UP bundle and run on the current thread until it halts.
pub fn run(
    kernel: &Path,
    alpine: &Path,
    data: &Path,
    cache: Option<&Path>,
    console: Arc<Console>,
) -> Result<i32> {
    run_configured(kernel, alpine, data, cache, console, BootOptions::default())
}

/// Boot a kernel with the Android Ethernet and host file devices.
pub fn run_with_services(
    kernel: &Path,
    alpine: &Path,
    data: &Path,
    cache: Option<&Path>,
    console: Arc<Console>,
    devices: GuestServices<'_>,
) -> Result<i32> {
    run_configured(
        kernel,
        alpine,
        data,
        cache,
        console,
        BootOptions {
            services: Some(devices),
            ..BootOptions::default()
        },
    )
}

/// Boot the Android UP bundle with the specified guest RAM and devices.
pub fn run_configured(
    kernel: &Path,
    alpine: &Path,
    data: &Path,
    cache: Option<&Path>,
    console: Arc<Console>,
    options: BootOptions<'_>,
) -> Result<i32> {
    run_guest(
        kernel,
        alpine,
        data,
        cache,
        console,
        options,
        |engine, wasm| Module::new(engine, wasm),
    )
}

#[cfg(target_os = "android")]
fn run_apk(
    assets: &Path,
    data: &Path,
    cache: &Path,
    console: Arc<Console>,
    digest: &str,
    shared: &Path,
    memory_mib: u32,
) -> Result<i32> {
    use sha2::{Digest, Sha256};
    run_guest(
        &assets.join("boot.wasm"),
        &assets.join("alpine.erofs"),
        data,
        Some(cache),
        console,
        BootOptions {
            memory_mib,
            services: Some(GuestServices {
                shared_folder: shared,
                streams: &assets.join("streams.js"),
                host_loopback: false,
            }),
        },
        |engine, _| {
            let compiled = fs::read(assets.join("kernel.cwasm"))?;
            ensure!(
                format!("{:x}", Sha256::digest(&compiled)) == digest,
                "the cached Android kernel does not match the APK"
            );
            // SAFETY: the expected digest comes from the signed APK. Its
            // kernel was produced by precompile_kernel for this Wasmtime
            // build and ABI. Only use the exact bytes we just verified.
            unsafe { Module::deserialize(engine, &compiled) }
        },
    )
}

fn run_guest(
    metadata: &Path,
    alpine: &Path,
    data: &Path,
    cache: Option<&Path>,
    console: Arc<Console>,
    options: BootOptions<'_>,
    load: impl FnOnce(&Engine, &[u8]) -> Result<Module>,
) -> Result<i32> {
    let result = boot(
        metadata,
        alpine,
        data,
        cache,
        console.clone(),
        options,
        load,
    );
    if let Err(error) = &result {
        console.write(format!("\r\n[Unkernel] {error:#}\r\n").as_bytes());
    }
    console.finish();
    result
}

fn boot(
    metadata: &Path,
    alpine: &Path,
    data: &Path,
    cache: Option<&Path>,
    console: Arc<Console>,
    options: BootOptions<'_>,
    load: impl FnOnce(&Engine, &[u8]) -> Result<Module>,
) -> Result<i32> {
    let memory_mib = options.memory_mib;
    ensure!(
        (128..=MAX_MEMORY_MIB).contains(&memory_mib),
        "guest RAM must be 128 to {MAX_MEMORY_MIB} MiB for a memory32 kernel"
    );
    // Linux sizes its RAM at boot from the fixed number of 64 KiB pages.
    let pages = memory_mib * 16;
    let wasm = fs::read(metadata)?;
    let boot = BootSections::read(&wasm)?;
    let mut config = kernel_config();
    if let Some(dir) = cache {
        let mut config_file = CacheConfig::new();
        config_file
            .with_directory(dir)
            .with_files_total_size_soft_limit(96 * 1024 * 1024);
        config.cache(Some(Cache::new(config_file)?));
    }
    let engine = Engine::new(&config)?;
    let module = load(&engine, &wasm)?;
    let needed_memory = module
        .imports()
        .find_map(|import| {
            if import.module() == "env"
                && import.name() == "memory"
                && let ExternType::Memory(memory) = import.ty()
            {
                Some(memory)
            } else {
                None
            }
        })
        .ok_or_else(|| format_err!("kernel must import env.memory"))?;
    ensure!(
        !needed_memory.is_shared() && !needed_memory.is_64(),
        "the Android host requires the single-CPU, memory32 kernel"
    );
    ensure!(
        needed_memory.minimum() <= u64::from(pages)
            && needed_memory
                .maximum()
                .is_none_or(|max| u64::from(pages) <= max),
        "kernel memory bounds reject {memory_mib} MiB"
    );

    let devices = options
        .services
        .map(|options| services::Devices::start(options, Arc::clone(&console)))
        .transpose()?;
    let mut store = Store::new(
        &engine,
        Host {
            console,
            memory: None,
            irq_address: None,
            started: Instant::now(),
            args: [
                b"vmlinux\0".to_vec(),
                [boot.command.as_bytes(), b"\0"].concat(),
            ],
            initrd: boot.initrd.to_vec(),
            initrd_pos: None,
            disks: [Disk::alpine(alpine)?, Disk::persistent(data, boot.disk)?],
            scheduler: Scheduler::default(),
            jit: Jit::default(),
            devices,
            framebuffer: None,
        },
    );
    drop(wasm);
    let memory = Memory::new(&mut store, MemoryType::new(pages, Some(pages)))
        .map_err(|error| format_err!("cannot allocate {memory_mib} MiB for Alpine: {error}"))?;
    store.data_mut().memory = Some(memory);

    let mut linker = Linker::new(&engine);
    linker.define(&store, "env", "memory", memory)?;
    wasi::link(&mut linker)?;
    disk::link(&mut linker)?;
    schedule::link(&mut linker)?;
    jit::link(&mut linker)?;
    services::link(&mut linker)?;
    media::link(&mut linker)?;
    link_devices(&mut linker)?;

    let instance = linker.instantiate(&mut store, &module)?;
    let irq_address = instance
        .get_global(&mut store, "wasm_host_irqs")
        .ok_or_else(|| format_err!("kernel does not export wasm_host_irqs"))?;
    let address = match irq_address.get(&mut store) {
        Val::I64(address) => address as usize,
        Val::I32(address) => address as u32 as usize,
        _ => return Err(format_err!("invalid kernel IRQ address")),
    };
    store.data_mut().irq_address = Some(address);
    store.data_mut().jit.table = instance.get_table(&mut store, "__indirect_function_table");

    let result = schedule::run(&mut store, instance);
    let sync = store.data().disks[1].sync();
    match result {
        Err(error) => match error.downcast_ref::<Exit>() {
            Some(Exit::Guest(code)) => {
                sync?;
                Ok(*code)
            }
            Some(Exit::Stopped) => {
                sync?;
                Ok(STOPPED)
            }
            None => Err(error),
        },
        Ok(()) => Err(format_err!("kernel returned without halting")),
    }
}

fn link_devices(linker: &mut Linker<Host>) -> Result<()> {
    const MODULE: &str = "unkernel";
    const ENODEV: i32 = -19;
    linker.func_wrap(
        MODULE,
        "wasm_dump_stacktrace",
        |mut caller: Caller<'_, Host>, ptr: u64, max: u64| -> Result<()> {
            if max > 0 {
                let trace = WasmBacktrace::capture(&caller).to_string();
                let count = trace.len().min((max - 1) as usize);
                let memory = caller.data().memory();
                let out = region_mut(memory.data_mut(&mut caller), ptr as usize, count + 1)?;
                out[..count].copy_from_slice(&trace.as_bytes()[..count]);
                out[count] = 0;
            }
            Ok(())
        },
    )?;
    linker.func_wrap(
        MODULE,
        "wasm_driver_console_size",
        |caller: Caller<'_, Host>| caller.data().console.size(),
    )?;
    linker.func_wrap(
        MODULE,
        "wasm_snapshot_point",
        |_: i32, _: i64, _: i64, _: i64| 0i32,
    )?;

    // Probe results mirror the SDK's absent devices. Explicit signatures
    // let the linker catch an incompatible kernel before it enters Linux.
    linker.func_wrap(MODULE, "wasm_driver_shm_init", |_: i32| ENODEV)?;
    linker.func_wrap(MODULE, "wasm_driver_shm_request", |_: i64, _: i32| 0i32)?;
    linker.func_wrap(MODULE, "wasm_driver_shm_reply", |_: i32, _: i32| {})?;
    linker.func_wrap(MODULE, "wasm_driver_shm_detach", |_: i32| {})?;
    linker.func_wrap(
        MODULE,
        "wasm_driver_shm_attach",
        |_: i32, _: i32, _: i32, _: i64, _: i64, _: i32| {},
    )?;
    linker.func_wrap(MODULE, "wasm_driver_virtio_init", |_: i32| 0i32)?;
    linker.func_wrap(MODULE, "wasm_driver_virtio_features", |_: i32| 0i64)?;
    linker.func_wrap(
        MODULE,
        "wasm_driver_virtio_set_features",
        |_: i32, _: i64| ENODEV,
    )?;
    linker.func_wrap(
        MODULE,
        "wasm_driver_virtio_config",
        |_: i32, _: i32, _: i64, _: i32, _: i32| {},
    )?;
    linker.func_wrap(MODULE, "wasm_driver_virtio_status", |_: i32, _: i32| {})?;
    linker.func_wrap(MODULE, "wasm_driver_virtio_queue_max", |_: i32, _: i32| {
        0i32
    })?;
    linker.func_wrap(
        MODULE,
        "wasm_driver_virtio_queue_set",
        |_: i32, _: i32, _: i32, _: i64, _: i64, _: i64| ENODEV,
    )?;
    linker.func_wrap(MODULE, "wasm_driver_virtio_interrupt", |_: i32| 0i32)?;
    linker.func_wrap(MODULE, "wasm_driver_virtio_notify", |_: i32, _: i32| {})?;

    Ok(())
}
