// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::collections::HashMap;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JIntArray, JString};
use jni::sys::{jbyteArray, jint, jlong};

use crate::Console;

static NEXT: AtomicI64 = AtomicI64::new(1);
static SESSIONS: OnceLock<Mutex<HashMap<jlong, Arc<Console>>>> = OnceLock::new();

fn sessions() -> &'static Mutex<HashMap<jlong, Arc<Console>>> {
    SESSIONS.get_or_init(Mutex::default)
}

fn get(id: jlong) -> Option<Arc<Console>> {
    sessions().lock().unwrap().get(&id).cloned()
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_create(_: JNIEnv, _: JClass) -> jlong {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let console = Arc::new(Console::default());
    console.media.enable();
    sessions().lock().unwrap().insert(id, console);
    id
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_run(
    mut env: JNIEnv,
    _: JClass,
    id: jlong,
    assets: JString,
    data: JString,
    cache: JString,
    digest: JString,
    shared: JString,
    memory_mib: jint,
) -> jint {
    let Some(console) = get(id) else { return 254 };
    let input = (|| -> jni::errors::Result<_> {
        let assets = PathBuf::from(String::from(env.get_string(&assets)?));
        let data = PathBuf::from(String::from(env.get_string(&data)?));
        let cache = PathBuf::from(String::from(env.get_string(&cache)?));
        let digest = String::from(env.get_string(&digest)?);
        let shared = PathBuf::from(String::from(env.get_string(&shared)?));
        Ok((assets, data, cache, digest, shared))
    })();
    let Ok((assets, data, cache, digest, shared)) = input else {
        console.finish();
        return 254;
    };
    crate::run_apk(
        &assets,
        &data,
        &cache,
        console,
        &digest,
        &shared,
        u32::try_from(memory_mib).unwrap_or(0),
    )
    .unwrap_or(254)
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_read(
    env: JNIEnv,
    _: JClass,
    id: jlong,
) -> jbyteArray {
    let Some(console) = get(id) else {
        return ptr::null_mut();
    };
    let mut bytes = [0; 16384];
    let n = console.read_output(&mut bytes);
    if n == 0 {
        return ptr::null_mut();
    }
    env.byte_array_from_slice(&bytes[..n])
        .map_or(ptr::null_mut(), JByteArray::into_raw)
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_write(
    env: JNIEnv,
    _: JClass,
    id: jlong,
    input: JByteArray,
) {
    if let Some(console) = get(id)
        && let Ok(bytes) = env.convert_byte_array(input)
    {
        console.send(&bytes);
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_resize(
    _: JNIEnv,
    _: JClass,
    id: jlong,
    cols: jint,
    rows: jint,
) {
    if let Some(console) = get(id)
        && let (Ok(cols), Ok(rows)) = (u16::try_from(cols), u16::try_from(rows))
        && cols != 0
        && rows != 0
    {
        console.resize(cols, rows);
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_stop(_: JNIEnv, _: JClass, id: jlong) {
    if let Some(console) = get(id) {
        console.stop();
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_destroy(_: JNIEnv, _: JClass, id: jlong) {
    if let Some(console) = sessions().lock().unwrap().remove(&id) {
        console.finish();
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_frame(
    env: JNIEnv,
    _: JClass,
    id: jlong,
    pixels: JIntArray,
) -> jlong {
    let Some(console) = get(id) else { return -1 };
    console.media.read_frame(&console, |frame| {
        env.set_int_array_region(&pixels, 0, frame).is_ok()
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_pointer(
    _: JNIEnv,
    _: JClass,
    id: jlong,
    x: jint,
    y: jint,
    button: jint,
) {
    if let Some(console) = get(id) {
        console.media.pointer(&console, x, y, button);
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_key(
    _: JNIEnv,
    _: JClass,
    id: jlong,
    code: jint,
    down: jni::sys::jboolean,
) {
    if let Some(console) = get(id)
        && let Ok(code) = u16::try_from(code)
    {
        console.media.key(&console, code, down != 0);
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_unkernel_android_NativeVm_readAudio(
    env: JNIEnv,
    _: JClass,
    id: jlong,
) -> jbyteArray {
    let Some(packet) = get(id).and_then(|console| console.media.read_audio()) else {
        return ptr::null_mut();
    };
    env.byte_array_from_slice(&packet)
        .map_or(ptr::null_mut(), JByteArray::into_raw)
}
