// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::os::fd::BorrowedFd;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JIntArray, JObject, JString, JValue};
use jni::sys::{jboolean, jbyteArray, jint, jlong};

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
    image: JString,
    data: JString,
    cache: JString,
    digest: JString,
    shared: JString,
    memory_mib: jint,
) -> jint {
    let Some(console) = get(id) else { return 254 };
    let input = (|| -> jni::errors::Result<_> {
        let assets = PathBuf::from(String::from(env.get_string(&assets)?));
        let image = PathBuf::from(String::from(env.get_string(&image)?));
        let data = PathBuf::from(String::from(env.get_string(&data)?));
        let cache = PathBuf::from(String::from(env.get_string(&cache)?));
        let digest = String::from(env.get_string(&digest)?);
        let shared = PathBuf::from(String::from(env.get_string(&shared)?));
        Ok((assets, image, data, cache, digest, shared))
    })();
    let Ok((assets, image, data, cache, digest, shared)) = input else {
        console.finish();
        return 254;
    };
    crate::run_apk(
        &assets,
        &image,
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
extern "system" fn Java_dev_unkernel_android_NativeVm_transferDisk(
    mut env: JNIEnv,
    _: JClass,
    disk: JString,
    descriptor: jint,
    restore: jboolean,
    state: JObject,
) {
    let result = (|| -> io::Result<()> {
        let path = PathBuf::from(String::from(
            env.get_string(&disk).map_err(io::Error::other)?,
        ));
        if descriptor < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid document descriptor",
            ));
        }
        // Java keeps its ParcelFileDescriptor open for the duration of this call.
        let owned = unsafe { BorrowedFd::borrow_raw(descriptor) }.try_clone_to_owned()?;
        let mut document = File::from(owned);
        let advance = |bytes, size| {
            let keep_going = env
                .call_method(
                    &state,
                    "advance",
                    "(JJ)Z",
                    &[JValue::Long(bytes as jlong), JValue::Long(size as jlong)],
                )
                .and_then(|value| value.z())
                .map_err(io::Error::other)?;
            if keep_going {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Disk transfer canceled",
                ))
            }
        };
        if restore != 0 {
            crate::restore_disk(&path, document, advance)
        } else {
            crate::backup_disk(&path, &mut document, advance)?;
            if document.metadata()?.is_file() {
                document.sync_all()?;
            }
            Ok(())
        }
    })();
    if let Err(error) = result
        && !env.exception_check().unwrap_or(true)
    {
        let _ = env.throw_new("java/io/IOException", error.to_string());
    }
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
extern "system" fn Java_dev_unkernel_android_NativeVm_powerOff(_: JNIEnv, _: JClass, id: jlong) {
    if let Some(console) = get(id) {
        console.request_poweroff();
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
