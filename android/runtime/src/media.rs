// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex};

use wasmtime::{Caller, Linker, Result};

use crate::guest_memory::{region, region_mut};
use crate::{Console, Host};

const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
const FRAME_PIXELS: usize = 1024 * 1024;
const MAX_INPUT: usize = 1024;
const MAX_AUDIO: usize = 64 * 1024;
const ENODEV: i64 = -19;
const IRQ_INPUT: u32 = 1 << 5;

#[derive(Clone, Copy)]
pub struct Framebuffer {
    address: usize,
    width: usize,
    height: usize,
    stride: usize,
}

#[derive(Default)]
struct Frame {
    pixels: Vec<i32>,
    shape: i64,
    ready: bool,
}

#[derive(Default)]
struct Audio {
    packets: VecDeque<Vec<u8>>,
    bytes: usize,
    frame_bytes: usize,
    ended: bool,
}

#[derive(Default)]
pub struct Media {
    enabled: AtomicBool,
    attached: AtomicBool,
    requested: AtomicBool,
    frame: Mutex<Frame>,
    input_mask: AtomicU32,
    input: Mutex<VecDeque<[u8; 12]>>,
    audio: Mutex<Audio>,
    audio_ready: Condvar,
}

impl Media {
    pub fn enable(&self) {
        self.enabled.store(true, Ordering::Release);
    }
    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    fn attach(&self, source: Option<Framebuffer>) {
        let mut frame = self.frame.lock().unwrap();
        frame.ready = false;
        self.attached.store(source.is_some(), Ordering::Release);
        self.requested.store(false, Ordering::Release);
        if source.is_none() {
            frame.pixels = Vec::new();
        }
    }

    pub fn read_frame(&self, console: &Console, copy: impl FnOnce(&[i32]) -> bool) -> i64 {
        let shape = {
            let mut frame = self.frame.lock().unwrap();
            if !self.attached.load(Ordering::Acquire) {
                return -1;
            }
            if frame.ready && copy(&frame.pixels) {
                frame.ready = false;
                frame.shape
            } else {
                0
            }
        };
        if !self.requested.swap(true, Ordering::AcqRel) {
            console.wake();
        }
        shape
    }

    pub fn key(&self, console: &Console, code: u16, pressed: bool) {
        if (1..=255).contains(&code) {
            self.input(console, 0, &[(1, code, i32::from(pressed))]);
        }
    }

    pub fn pointer(&self, console: &Console, x: i32, y: i32, button: i32) {
        let mut events = [
            (3, 0, x.clamp(0, 32767)),
            (3, 1, y.clamp(0, 32767)),
            (1, 0x110, 0),
        ];
        if button >= 0 {
            events[2].2 = i32::from(button != 0);
            self.input(console, 2, &events);
        } else {
            self.input(console, 2, &events[..2]);
        }
    }

    fn input(&self, console: &Console, device: u16, records: &[(u16, u16, i32)]) {
        {
            let mut queue = self.input.lock().unwrap();
            if self.input_mask.load(Ordering::Relaxed) & (1 << device) == 0
                || queue.len() + records.len() + 1 > MAX_INPUT
            {
                return;
            }

            for (kind, code, value) in records.iter().copied().chain([(0, 0, 0)]) {
                let mut record = [0; 12];
                record[..2].copy_from_slice(&device.to_le_bytes());
                record[2..4].copy_from_slice(&kind.to_le_bytes());
                record[4..6].copy_from_slice(&code.to_le_bytes());
                record[8..12].copy_from_slice(&value.to_le_bytes());
                queue.push_back(record);
            }
        }
        console.interrupt(IRQ_INPUT);
    }

    fn input_state(&self, mask: u32) {
        let mut queue = self.input.lock().unwrap();
        self.input_mask.store(mask, Ordering::Release);
        queue.retain(|record| mask & (1 << record[0]) != 0);
    }

    fn sound_event(&self, event: u32, rate: u32, channels: u32, format: u32) {
        let mut audio = self.audio.lock().unwrap();
        let packet = match (event, rate) {
            (2, 8_000..=48_000) if (1..=2).contains(&channels) && (1..=2).contains(&format) => {
                audio.frame_bytes = (channels * format) as usize;
                audio.packets.clear();
                audio.bytes = 0;
                let mut packet = vec![1];
                packet.extend_from_slice(&rate.to_le_bytes());
                packet.extend_from_slice(&channels.to_le_bytes());
                packet.extend_from_slice(&format.to_le_bytes());
                packet
            }
            (3, _) => vec![2], // start
            (4, 1) => vec![5], // drain
            (4, _) => {
                audio.packets.clear();
                audio.bytes = 0;
                vec![4] // discard pending audio
            }
            (0, _) => {
                audio.frame_bytes = 0;
                vec![6] // close the stream
            }
            _ => return,
        };
        if audio.packets.len() < 256 {
            audio.packets.push_back(packet);
        }
        self.audio_ready.notify_one();
    }

    fn sound_data(&self, buffer: &[u8]) -> usize {
        let mut audio = self.audio.lock().unwrap();
        let size = audio.frame_bytes;
        if size == 0 || audio.packets.len() >= 256 {
            return 0;
        }
        let frames = buffer.len().min(MAX_AUDIO - audio.bytes) / size;
        if frames != 0 {
            let mut packet = Vec::with_capacity(frames * size + 1);
            packet.push(3);
            packet.extend_from_slice(&buffer[..frames * size]);
            audio.bytes += frames * size;
            audio.packets.push_back(packet);
            self.audio_ready.notify_one();
        }
        frames
    }

    pub fn read_audio(&self) -> Option<Vec<u8>> {
        let audio = self.audio.lock().unwrap();
        let mut audio = self
            .audio_ready
            .wait_while(audio, |audio| audio.packets.is_empty() && !audio.ended)
            .unwrap();
        let packet = audio.packets.pop_front()?;
        if packet[0] == 3 {
            audio.bytes -= packet.len() - 1;
        }
        Some(packet)
    }

    pub fn finish(&self) {
        self.attach(None);
        let mut audio = self.audio.lock().unwrap();
        audio.ended = true;
        audio.packets.clear();
        audio.bytes = 0;
        self.audio_ready.notify_all();
    }
}

// Called at a WASI boundary on the VM thread, so never borrow Wasmtime
// memory concurrently. A hidden display never requests a framebuffer copy.
pub fn capture(caller: &mut Caller<'_, Host>) -> Result<()> {
    let host = caller.data();
    let Some(source) = host.framebuffer else {
        return Ok(());
    };
    if !host.console.media.requested.swap(false, Ordering::AcqRel) {
        return Ok(());
    }
    let linear = host.memory().data(&*caller);
    let bytes = region(linear, source.address, source.stride * source.height)?;
    let mut frame = host.console.media.frame.lock().unwrap();
    frame.pixels.resize(source.width * source.height, 0);
    for (row, output) in bytes
        .chunks_exact(source.stride)
        .zip(frame.pixels.chunks_exact_mut(source.width))
    {
        for (pixel, dest) in row.chunks_exact(4).zip(output) {
            *dest = (u32::from_le_bytes(pixel.try_into().unwrap()) | 0xff000000) as i32;
        }
    }
    frame.shape = ((source.width as i64) << 32) | source.height as i64;
    frame.ready = true;
    Ok(())
}

pub fn link(linker: &mut Linker<Host>) -> Result<()> {
    let module = "unkernel";
    linker.func_wrap(module, "wasm_driver_fb_init", |caller: Caller<'_, Host>| {
        if caller.data().console.media.enabled() {
            0i64
        } else {
            ENODEV
        }
    })?;
    linker.func_wrap(module, "wasm_driver_fb_mode", || (640u32 << 16) | 480)?;
    linker.func_wrap(
        module,
        "wasm_driver_fb_attach",
        |mut caller: Caller<'_, Host>,
         ptr: u64,
         width: u32,
         height: u32,
         stride: u32,
         format: u32|
         -> Result<u32> {
            let (width, height, stride) = (width as usize, height as usize, stride as usize);
            let state = if ptr != 0
                && format == XRGB8888
                && (width > 0 && height > 0)
                && width.saturating_mul(height) <= FRAME_PIXELS
                && stride >= width * 4
                && stride.saturating_mul(height) <= FRAME_PIXELS * 4
                && region(
                    caller.data().memory().data(&caller),
                    ptr as usize,
                    stride * height,
                )
                .is_ok()
            {
                Some(Framebuffer {
                    address: ptr as usize,
                    width,
                    height,
                    stride,
                })
            } else {
                None
            };
            caller.data_mut().framebuffer = state;
            caller.data().console.media.attach(state);
            Ok(0)
        },
    )?;

    linker.func_wrap(
        module,
        "wasm_driver_input_init",
        |caller: Caller<'_, Host>| {
            if caller.data().console.media.enabled() {
                0i64
            } else {
                ENODEV
            }
        },
    )?;
    linker.func_wrap(
        module,
        "wasm_driver_input_state",
        |caller: Caller<'_, Host>, mask: u32| {
            caller.data().console.media.input_state(mask);
        },
    )?;
    linker.func_wrap(
        module,
        "wasm_driver_input_read",
        |mut caller: Caller<'_, Host>, ptr: u64, max: u64| -> Result<u64> {
            let memory = caller.data().memory();
            let (bytes, host) = memory.data_and_store_mut(&mut caller);
            let mut queue = host.console.media.input.lock().unwrap();
            let count = queue.len().min(max as usize);
            let output = region_mut(bytes, ptr as usize, 12 * count)?;
            for (dest, record) in output.chunks_exact_mut(12).zip(queue.drain(..count)) {
                dest.copy_from_slice(&record);
            }
            Ok(count as u64)
        },
    )?;

    linker.func_wrap(
        module,
        "wasm_driver_sound_init",
        |caller: Caller<'_, Host>| {
            if caller.data().console.media.enabled() {
                48_000i64
            } else {
                ENODEV
            }
        },
    )?;
    linker.func_wrap(
        module,
        "wasm_driver_sound_event",
        |caller: Caller<'_, Host>, event: u32, rate: u32, channels: u32, format: u32| {
            caller
                .data()
                .console
                .media
                .sound_event(event, rate, channels, format);
        },
    )?;
    linker.func_wrap(
        module,
        "wasm_driver_sound_write",
        |caller: Caller<'_, Host>, ptr: u64, size: u64| -> Result<u64> {
            let host = caller.data();
            let bytes = region(host.memory().data(&caller), ptr as usize, size as usize)?;
            Ok(host.console.media.sound_data(bytes) as u64)
        },
    )?;
    Ok(())
}
