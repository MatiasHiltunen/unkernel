// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::collections::HashMap;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JString};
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
    sessions()
        .lock()
        .unwrap()
        .insert(id, Arc::new(Console::default()));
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
) -> jint {
    let Some(console) = get(id) else { return 254 };
    let input = (|| -> jni::errors::Result<_> {
        let assets = PathBuf::from(String::from(env.get_string(&assets)?));
        let data = PathBuf::from(String::from(env.get_string(&data)?));
        let cache = PathBuf::from(String::from(env.get_string(&cache)?));
        let digest = String::from(env.get_string(&digest)?);
        Ok((assets, data, cache, digest))
    })();
    let Ok((assets, data, cache, digest)) = input else {
        console.finish();
        return 254;
    };
    crate::run_apk(&assets, &data, &cache, console, &digest).unwrap_or(254)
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
