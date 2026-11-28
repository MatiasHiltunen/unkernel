// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

const INPUT_LIMIT: usize = 128 * 1024;
const OUTPUT_LIMIT: usize = 1024 * 1024;
pub const IRQ_CONSOLE: u32 = 1 << 1;
const WAKE_HOST: u32 = 1 << 31;

#[derive(Default)]
struct Queues {
    input: VecDeque<u8>,
    output: VecDeque<u8>,
    finished: bool,
}

#[derive(Default)]
pub struct Console {
    pub media: crate::media::Media,
    queues: Mutex<Queues>,
    input_ready: Condvar,
    output_ready: Condvar,
    size: AtomicU32,
    interrupts: AtomicU32,
    stopped: AtomicBool,
    pub(crate) poweroff: tokio::sync::Notify,
}

impl Console {
    pub fn send(&self, bytes: &[u8]) -> usize {
        let mut queues = self.queues.lock().unwrap();
        if queues.finished || self.stopped() {
            return 0;
        }
        let accept = bytes.len().min(INPUT_LIMIT - queues.input.len());
        queues.input.extend(&bytes[..accept]);
        if accept > 0 {
            self.raise_console_irq();
        }
        accept
    }

    pub fn resize(&self, columns: u16, rows: u16) {
        let _queues = self.queues.lock().unwrap();
        let size = u32::from(columns) | (u32::from(rows) << 16);
        if self.size.swap(size, Ordering::Relaxed) != size {
            self.raise_console_irq();
        }
    }

    pub fn interrupt(&self, bits: u32) {
        let _queues = self.queues.lock().unwrap();
        self.raise_irq(bits);
    }

    pub fn wake(&self) {
        self.interrupt(WAKE_HOST);
    }

    fn raise_console_irq(&self) {
        self.raise_irq(IRQ_CONSOLE);
    }

    fn raise_irq(&self, bits: u32) {
        self.interrupts.fetch_or(bits, Ordering::AcqRel);
        self.input_ready.notify_one();
    }

    pub fn size(&self) -> u32 {
        self.size.load(Ordering::Relaxed)
    }

    pub fn take_interrupts(&self) -> u32 {
        // Clock reads are frequent. Only write to the shared atomic when
        // there is work, keeping uncontended reads cheap on the VM thread.
        if self.interrupts.load(Ordering::Acquire) == 0 {
            return 0;
        }
        self.interrupts.swap(0, Ordering::AcqRel) & !WAKE_HOST
    }

    pub fn stop(&self) {
        let _queues = self.queues.lock().unwrap();
        self.stopped.store(true, Ordering::Release);
        self.input_ready.notify_one();
    }

    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// Ask the guest's init to shut down through its management socket.
    pub fn request_poweroff(&self) {
        self.poweroff.notify_one();
    }

    pub fn input_len(&self) -> usize {
        self.queues.lock().unwrap().input.len()
    }

    pub fn read_input(&self, out: &mut [u8]) -> usize {
        let mut queues = self.queues.lock().unwrap();
        drain(&mut queues.input, out)
    }

    pub fn wait_for_input(&self, timeout: Duration, watch_stdin: bool) {
        let queues = self.queues.lock().unwrap();
        if !self.stopped()
            && (!watch_stdin || queues.input.is_empty())
            && self.interrupts.load(Ordering::Acquire) == 0
        {
            // The kernel accepts a spurious wake as a poll with zero events.
            drop(self.input_ready.wait_timeout(queues, timeout).unwrap());
        }
    }

    pub fn write(&self, bytes: &[u8]) {
        let mut queues = self.queues.lock().unwrap();
        let bytes = &bytes[bytes.len().saturating_sub(OUTPUT_LIMIT)..];
        let excess = (queues.output.len() + bytes.len()).saturating_sub(OUTPUT_LIMIT);
        queues.output.drain(..excess);
        queues.output.extend(bytes);
        self.output_ready.notify_one();
    }

    pub fn read_output(&self, out: &mut [u8]) -> usize {
        let queues = self.queues.lock().unwrap();
        let mut queues = self
            .output_ready
            .wait_while(queues, |q| q.output.is_empty() && !q.finished)
            .unwrap();
        drain(&mut queues.output, out)
    }

    pub fn finish(&self) {
        self.queues.lock().unwrap().finished = true;
        self.output_ready.notify_all();
        self.media.finish();
    }
}

fn drain(queue: &mut VecDeque<u8>, out: &mut [u8]) -> usize {
    let count = out.len().min(queue.len());
    let (front, back) = queue.as_slices();
    let first = front.len().min(count);
    out[..first].copy_from_slice(&front[..first]);
    out[first..count].copy_from_slice(&back[..count - first]);
    queue.drain(..count);
    count
}
