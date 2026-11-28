// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

mod files;
mod net;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rquickjs::function::Opt;
use rquickjs::loader::{BuiltinLoader, BuiltinResolver};
use rquickjs::{
    CatchResultExt, Context, Ctx, Exception, Function, Module, Object, Runtime, TypedArray,
};
use tokio::sync::{mpsc, oneshot};
use wasmtime::{Caller, Linker, Result, format_err};

use crate::guest_memory::{region, write};
use crate::{Console, Host};

pub struct Options<'a> {
    pub shared_folder: &'a Path,
    pub streams: &'a Path,
    pub host_loopback: bool,
}

const IRQ_NET: u32 = 1 << 2;
const IRQ_VSOCK: u32 = 1 << 6;
const ENODEV: i32 = -19;
const EAGAIN: i32 = -11;
const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
const MAX_ETHERNET_FRAME: usize = 14 + 65_535;
const MAX_VSOCK_FRAME: usize = 44 + 65_536;

enum Event {
    PowerOff,
    Net(Vec<u8>),
    Vsock(Vec<u8>),
    VsockReady(u32, u32),
    Socket(u32, net::Message),
    Lookup(u32, Vec<String>, Option<&'static str>),
}

struct Ports {
    console: Arc<Console>,
    net: Mutex<VecDeque<Vec<u8>>>,
    vsock: Mutex<VecDeque<Vec<u8>>>,
    retry: AtomicBool,
}

impl Ports {
    fn receive(&self, device: &str, bytes: &[u8]) -> bool {
        let (queue, irq, limit, size) = match device {
            "net" => (&self.net, IRQ_NET, 256, MAX_ETHERNET_FRAME),
            "vsock" => (&self.vsock, IRQ_VSOCK, 2048, MAX_VSOCK_FRAME),
            _ => return false,
        };
        {
            let mut queue = queue.lock().unwrap();
            if bytes.len() > size || queue.len() >= limit {
                return false;
            }
            queue.push_back(bytes.to_vec());
        }
        self.console.interrupt(irq);
        true
    }
}

pub struct Devices {
    tx: mpsc::Sender<Event>,
    ports: Arc<Ports>,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Devices {
    pub fn start(options: Options<'_>, console: Arc<Console>) -> Result<Self> {
        let streams = std::fs::read(options.streams)?;
        let share = files::Share::open(options.shared_folder)?;
        let host_loopback = options.host_loopback;
        let ports = Arc::new(Ports {
            console,
            net: Mutex::default(),
            vsock: Mutex::default(),
            retry: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::channel(128);
        let (stop, stopped) = oneshot::channel();
        let (ready, started) = std_mpsc::sync_channel(1);
        let worker_ports = Arc::clone(&ports);
        let worker_tx = tx.clone();
        let worker = thread::Builder::new()
            .name("unkernel-devices".into())
            .spawn(move || {
                let result = (|| -> Result<()> {
                    let reactor = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?;
                    let result = reactor.block_on(service(
                        &streams,
                        share,
                        host_loopback,
                        &worker_ports,
                        worker_tx,
                        rx,
                        stopped,
                        &ready,
                    ));
                    // DNS runs in blocking OS resolver jobs. VM shutdown does not
                    // wait for a resolver that is disconnected or timing out.
                    reactor.shutdown_background();
                    result
                })();
                if let Err(error) = result {
                    let _ = ready.try_send(Err(error.to_string()));
                    log(&worker_ports.console, &error.to_string());
                }
            })?;
        let result = Self {
            tx,
            ports,
            stop: Some(stop),
            worker: Some(worker),
        };
        match started.recv() {
            Ok(Ok(())) => Ok(result),
            Ok(Err(error)) => Err(format_err!("Android devices failed to start: {error}")),
            Err(_) => Err(format_err!("Android device worker exited during setup")),
        }
    }
}

impl Drop for Devices {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn log(console: &Console, message: &str) {
    console.write(format!("\r\n[Unkernel] {message}\r\n").as_bytes());
}

async fn service(
    streams: &[u8],
    share: files::Share,
    host_loopback: bool,
    ports: &Arc<Ports>,
    tx: mpsc::Sender<Event>,
    mut rx: mpsc::Receiver<Event>,
    mut stop: oneshot::Receiver<()>,
    ready: &std_mpsc::SyncSender<std::result::Result<(), String>>,
) -> Result<()> {
    let rt = Runtime::new().map_err(|e| format_err!("{e}"))?;
    rt.set_memory_limit(64 * 1024 * 1024);
    rt.set_max_stack_size(512 * 1024);
    let mut resolver = BuiltinResolver::default();
    let mut loader = BuiltinLoader::default();
    macro_rules! module {
        ($name:literal) => {{
            resolver.add_module(concat!($name, ".ts"));
            loader.add_module(
                concat!($name, ".ts"),
                include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".ts")).as_slice(),
            );
        }};
    }
    module!("net");
    module!("output");
    module!("vsock");
    module!("9p");
    module!("fs");
    module!("mounts");
    module!("tty");
    module!("memfs");
    rt.set_loader(resolver, loader);
    let context = Context::full(&rt).map_err(|e| format_err!("{e}"))?;
    let net = Rc::new(RefCell::new(net::Net::new(tx)));

    context.with(|ctx| {
        let loaded = (|| -> rquickjs::Result<()> {
            let globals = ctx.globals();
            globals.set("__hostLoopback", host_loopback)?;
            install(&ctx, &globals, Arc::clone(ports), Rc::clone(&net))?;
            share.install(&ctx, &globals)?;
            ctx.eval::<(), _>(include_bytes!("../../host/bootstrap.js").as_slice())?;
            ctx.eval::<(), _>(streams)?;
            Module::evaluate(
                ctx.clone(),
                "bridge.js",
                include_bytes!("../../host/bridge.js").as_slice(),
            )?
            .finish::<()>()?;
            Ok(())
        })();
        loaded.catch(&ctx).map_err(|e| format_err!("{e}"))
    })?;
    let _ = ready.send(Ok(()));

    loop {
        if stop.try_recv().is_ok() {
            break;
        }
        while rt.execute_pending_job().map_err(|e| format_err!("{e}"))? {}
        let timing = context.with(|ctx| {
            let result = ctx
                .globals()
                .get::<_, Function>("__timers")
                .and_then(|timers| timers.call::<_, u64>(()));
            result.catch(&ctx).map_err(|e| format_err!("{e}"))
        })?;

        if rt.is_job_pending() {
            continue;
        }

        let event = tokio::select! {
            biased;
            _ = &mut stop => break,
            _ = ports.console.poweroff.notified() => Some(Event::PowerOff),
            event = rx.recv() => event,
            _ = tokio::time::sleep(Duration::from_millis(timing)) => continue,
        };
        let Some(event) = event else { break };
        if ports.retry.swap(false, Ordering::AcqRel) {
            ports.console.interrupt(IRQ_VSOCK);
        }
        if matches!(event, Event::Lookup(..)) {
            net.borrow_mut().looked_up();
        }
        context.with(|ctx| {
            fire(&ctx, event)
                .catch(&ctx)
                .map_err(|e| format_err!("{e}"))
        })?;
    }
    Ok(())
}

fn install<'js>(
    ctx: &Ctx<'js>,
    globals: &Object<'js>,
    ports: Arc<Ports>,
    net: Rc<RefCell<net::Net>>,
) -> rquickjs::Result<()> {
    let started = Instant::now();
    globals.set(
        "__clock",
        Function::new(ctx.clone(), move || {
            started.elapsed().as_secs_f64() * 1000.0
        })?,
    )?;
    let console = Arc::clone(&ports.console);
    globals.set(
        "__log",
        Function::new(ctx.clone(), move |message: String| log(&console, &message))?,
    )?;
    globals.set(
        "__encode",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, value: String| {
            TypedArray::<u8>::new(ctx, value.into_bytes())
        })?,
    )?;
    globals.set(
        "__decode",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, buffer: TypedArray<'js, u8>, fatal: bool| {
                // The borrow stays within this callback and no JS is called with it live.
                let bytes = unsafe { buffer.as_bytes() }
                    .ok_or_else(|| Exception::throw_message(&ctx, "detached input"))?;
                if fatal {
                    std::str::from_utf8(bytes)
                        .map(str::to_owned)
                        .map_err(|_| Exception::throw_type(&ctx, "invalid UTF-8"))
                } else {
                    Ok(String::from_utf8_lossy(bytes).into_owned())
                }
            },
        )?,
    )?;
    globals.set(
        "__random",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, len: u32| {
            if len > 65_536 {
                return Err(Exception::throw_range(&ctx, "too many random bytes"));
            }
            let mut bytes = vec![0; len as usize];
            getrandom::fill(&mut bytes)
                .map_err(|_| Exception::throw_message(&ctx, "entropy unavailable"))?;
            TypedArray::<u8>::new(ctx, bytes)
        })?,
    )?;
    globals.set(
        "__receive",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, device: String, bytes: TypedArray<'js, u8>| {
                // Ports::receive copies the bytes before returning to JS.
                let bytes = unsafe { bytes.as_bytes() }
                    .ok_or_else(|| Exception::throw_message(&ctx, "detached packet"))?;
                if !ports.receive(&device, bytes) && device == "vsock" {
                    return Err(Exception::throw_message(
                        &ctx,
                        "vsock receive queue exhausted",
                    ));
                }
                Ok::<_, rquickjs::Error>(())
            },
        )?,
    )?;
    let open = Rc::clone(&net);
    globals.set(
        "__socketOpen",
        Function::new(
            ctx.clone(),
            move |id: u32, kind: String, host: String, port: u16| {
                open.borrow_mut().open(id, &kind, &host, port)
            },
        )?,
    )?;
    let action = Rc::clone(&net);
    globals.set(
        "__socketAction",
        Function::new(
            ctx.clone(),
            move |id: u32, op: String, data: Opt<TypedArray<'js, u8>>| {
                // The socket action copies a write before the next JS instruction.
                let bytes = data
                    .0
                    .as_ref()
                    .and_then(|array| unsafe { array.as_bytes() });
                action.borrow_mut().action(id, &op, bytes)
            },
        )?,
    )?;
    globals.set(
        "__lookup",
        Function::new(ctx.clone(), move |id: u32, name: String| {
            net.borrow_mut().lookup(id, name)
        })?,
    )?;
    Ok(())
}

fn fire(ctx: &Ctx<'_>, event: Event) -> rquickjs::Result<()> {
    let dev: Object = ctx.globals().get("__devices")?;
    let call = |name| dev.get::<_, Function>(name);
    match event {
        Event::PowerOff => call("powerOff")?.call(()),
        Event::Net(packet) => call("net")?.call((TypedArray::<u8>::new(ctx.clone(), packet)?,)),
        Event::Vsock(packet) => call("vsock")?.call((TypedArray::<u8>::new(ctx.clone(), packet)?,)),
        Event::VsockReady(cid, size) => call("vsockReady")?.call((cid, size)),
        Event::Lookup(id, addresses, error) => call("lookupEvent")?.call((id, addresses, error)),
        Event::Socket(id, event) => {
            let callback = call("socketEvent")?;
            match event {
                net::Message::Connect => callback.call((id, "connect")),
                net::Message::End => callback.call((id, "end")),
                net::Message::Drain(bytes) => callback.call((id, "drain", bytes)),
                net::Message::Data(bytes) => {
                    callback.call((id, "data", TypedArray::<u8>::new(ctx.clone(), bytes)?))
                }
                net::Message::Close(code) => callback.call((id, "close", (), code)),
            }
        }
    }
}

pub fn link(linker: &mut Linker<Host>) -> Result<()> {
    let module = "unkernel";
    linker.func_wrap(
        module,
        "wasm_driver_net_init",
        |mut caller: Caller<'_, Host>, ptr: u64| -> Result<i64> {
            if caller.data().devices.is_none() {
                return Ok(-1);
            }
            let memory = caller.data().memory();
            write(memory.data_mut(&mut caller), ptr as usize, &MAC)?;
            Ok(0)
        },
    )?;
    linker.func_wrap(
        module,
        "wasm_driver_net_send",
        |caller: Caller<'_, Host>, ptr: u64, size: u64| -> Result<u64> {
            if size as usize <= MAX_ETHERNET_FRAME
                && let Some(devices) = &caller.data().devices
            {
                let memory = caller.data().memory();
                let bytes = region(memory.data(&caller), ptr as usize, size as usize)?;
                // Ethernet frames may be dropped on congestion. TCP retransmits.
                let _ = devices.tx.try_send(Event::Net(bytes.to_vec()));
            }
            Ok(size)
        },
    )?;
    linker.func_wrap(
        module,
        "wasm_driver_net_rx_len",
        |caller: Caller<'_, Host>| queue_len(&caller, false) as u64,
    )?;
    linker.func_wrap(
        module,
        "wasm_driver_net_recv",
        |mut caller: Caller<'_, Host>, ptr: u64, max: u64| -> Result<u64> {
            Ok(receive(&mut caller, false, ptr as usize, max as usize)? as u64)
        },
    )?;

    linker.func_wrap(
        module,
        "wasm_driver_vsock_init",
        |caller: Caller<'_, Host>, cid: u32, max: u32| {
            let Some(devices) = &caller.data().devices else {
                return ENODEV;
            };
            if devices.tx.try_send(Event::VsockReady(cid, max)).is_ok() {
                0
            } else {
                ENODEV
            }
        },
    )?;
    linker.func_wrap(
        module,
        "wasm_driver_vsock_send",
        |caller: Caller<'_, Host>, hdr: u64, data: u64, len: u32| -> Result<i32> {
            let Some(devices) = &caller.data().devices else {
                return Ok(ENODEV);
            };
            if 44 + len as usize > MAX_VSOCK_FRAME {
                return Ok(-libc::EMSGSIZE);
            }
            let memory = caller.data().memory();
            let bytes = memory.data(&caller);
            let mut packet = region(bytes, hdr as usize, 44)?.to_vec();
            if len != 0 {
                packet.extend_from_slice(region(bytes, data as usize, len as usize)?);
            }
            // Set retry before try_send to pair with the receiver draining a full queue.
            devices.ports.retry.store(true, Ordering::Release);
            match devices.tx.try_send(Event::Vsock(packet)) {
                Ok(()) => Ok(0),
                Err(mpsc::error::TrySendError::Full(_)) => Ok(EAGAIN),
                Err(mpsc::error::TrySendError::Closed(_)) => Ok(ENODEV),
            }
        },
    )?;
    linker.func_wrap(
        module,
        "wasm_driver_vsock_rx_len",
        |caller: Caller<'_, Host>| queue_len(&caller, true),
    )?;
    linker.func_wrap(
        module,
        "wasm_driver_vsock_recv",
        |mut caller: Caller<'_, Host>, ptr: u64, max: u32| -> Result<u32> {
            receive(&mut caller, true, ptr as usize, max as usize)
        },
    )?;
    linker.func_wrap(module, "wasm_driver_vsock_keep", |_: i32, _: i32| 0i32)?;
    Ok(())
}

fn queue_len(caller: &Caller<'_, Host>, vsock: bool) -> u32 {
    let Some(devices) = &caller.data().devices else {
        return 0;
    };
    let queue = if vsock {
        &devices.ports.vsock
    } else {
        &devices.ports.net
    };
    queue
        .lock()
        .unwrap()
        .front()
        .map_or(0, |bytes| bytes.len() as u32)
}

fn receive(caller: &mut Caller<'_, Host>, vsock: bool, ptr: usize, max: usize) -> Result<u32> {
    let memory = caller.data().memory();
    let (buffer, host) = memory.data_and_store_mut(caller);
    let Some(devices) = &host.devices else {
        return Ok(0);
    };
    let queue = if vsock {
        &devices.ports.vsock
    } else {
        &devices.ports.net
    };
    let Some(packet) = queue.lock().unwrap().pop_front() else {
        return Ok(0);
    };
    let size = max.min(packet.len());
    write(buffer, ptr, &packet[..size])?;
    Ok(size as u32)
}
