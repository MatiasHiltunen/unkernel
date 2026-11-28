// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

use cap_std::ambient_authority;
use cap_std::fs::{
    Dir, DirBuilder, DirBuilderExt, File, FileExt, Metadata, MetadataExt, OpenOptions,
    OpenOptionsExt, Permissions, PermissionsExt,
};
use rquickjs::function::Opt;
use rquickjs::{Ctx, Exception, Function, IntoJs, Object, TypedArray, Value};
use serde_json::{Value as Json, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::path::{Component, Path};
use std::rc::Rc;

const MAX_OPEN: usize = 1024;
const MAX_TRANSFER: usize = 256 * 1024;
const MAX_LIST: usize = 16 * 1024;

pub struct Share {
    dir: Dir,
    next: u32,
    open: HashMap<u32, File>,
}

enum Reply {
    Nothing,
    Number(u32),
    Json(Json),
    Bytes(Vec<u8>),
}

impl Share {
    pub fn open(dir: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            dir: Dir::open_ambient_dir(dir, ambient_authority())?,
            next: 1,
            open: HashMap::new(),
        })
    }

    pub fn install<'js>(self, ctx: &Ctx<'js>, globals: &Object<'js>) -> rquickjs::Result<()> {
        let files = Rc::new(RefCell::new(self));
        globals.set(
            "__file",
            Function::new(
                ctx.clone(),
                move |ctx: Ctx<'js>,
                      op: String,
                      arguments: String,
                      data: Opt<TypedArray<'js, u8>>|
                      -> rquickjs::Result<Value<'js>> {
                    let arguments: Vec<Json> = serde_json::from_str(&arguments)
                        .map_err(|_| Exception::throw_message(&ctx, "EINVAL"))?;
                    let empty = [];
                    // No JS runs while the shared buffer is borrowed.
                    let bytes = match data.0.as_ref() {
                        Some(data) => unsafe { data.as_bytes() }
                            .ok_or_else(|| Exception::throw_message(&ctx, "EINVAL"))?,
                        None => &empty,
                    };
                    let result = files
                        .borrow_mut()
                        .call(&op, &arguments, bytes)
                        .map_err(|error| Exception::throw_message(&ctx, errno(&error)))?;
                    match result {
                        Reply::Nothing => ().into_js(&ctx),
                        Reply::Number(n) => n.into_js(&ctx),
                        Reply::Json(value) => value.to_string().into_js(&ctx),
                        Reply::Bytes(data) => {
                            TypedArray::<u8>::new(ctx.clone(), data)?.into_js(&ctx)
                        }
                    }
                },
            )?,
        )
    }

    fn call(&mut self, op: &str, args: &[Json], bytes: &[u8]) -> io::Result<Reply> {
        match op {
            "stat" => Ok(Reply::Json(attributes(
                &self.dir.symlink_metadata(path(args, 0)?)?,
            )?)),
            "list" => {
                let mut entries = Vec::new();
                for entry in self.dir.read_dir(path(args, 0)?)? {
                    let entry = entry?;
                    let Some(name) = entry.file_name().into_string().ok() else {
                        continue;
                    };
                    let kind = entry.file_type()?;
                    if kind.is_file() || kind.is_dir() {
                        let meta = entry.metadata()?;
                        entries.push(
                            json!({"name": name, "type": if kind.is_dir() { "dir" } else { "file" },
                                            "ino": meta.ino().to_string()}),
                        );
                    }
                    if entries.len() > MAX_LIST {
                        return Err(io::Error::from_raw_os_error(libc::EOVERFLOW));
                    }
                }
                Ok(Reply::Json(entries.into()))
            }
            "open" | "create" => {
                let relative = path(args, 0)?;
                let mut options = OpenOptions::new();
                if op == "create" {
                    options
                        .read(true)
                        .write(true)
                        .create_new(true)
                        .mode(number(args, 1)? as u32 & 0o777);
                } else {
                    let flags = args.get(1).ok_or_else(invalid)?;
                    let yes = |name| flags.get(name).and_then(Json::as_bool).unwrap_or(false);
                    // 9p resolves append positions before calling write().
                    options
                        .read(yes("read"))
                        .write(yes("write"))
                        .truncate(yes("truncate"));
                }
                if self.open.len() >= MAX_OPEN {
                    return Err(io::Error::from_raw_os_error(libc::EMFILE));
                }
                if op == "open" && !self.dir.symlink_metadata(relative)?.is_file() {
                    return Err(io::Error::from_raw_os_error(libc::EISDIR));
                }
                let file = self.dir.open_with(relative, &options)?;
                let id = self.next;
                self.next = self.next.wrapping_add(1);
                self.open.insert(id, file);
                Ok(Reply::Number(id))
            }
            "read" => {
                let len = number(args, 2)?.min(MAX_TRANSFER as u64) as usize;
                let mut buf = vec![0; len];
                let len = self.file(args)?.read_at(&mut buf, number(args, 1)?)?;
                buf.truncate(len);
                Ok(Reply::Bytes(buf))
            }
            "write" => {
                if bytes.len() > MAX_TRANSFER {
                    return Err(invalid());
                }
                let count = self.file(args)?.write_at(bytes, number(args, 1)?)?;
                Ok(Reply::Number(count as u32))
            }
            "fstat" => Ok(Reply::Json(attributes(&self.file(args)?.metadata()?)?)),
            "fattr" => {
                apply_attrs(self.file(args)?, args.get(1).ok_or_else(invalid)?)?;
                Ok(Reply::Nothing)
            }
            "attr" => {
                let relative = path(args, 0)?;
                let attr = args.get(1).ok_or_else(invalid)?;
                let file = self.dir.open_with(
                    relative,
                    OpenOptions::new()
                        .read(true)
                        .write(attr.get("size").is_some()),
                )?;
                apply_attrs(&file, attr)?;
                Ok(Reply::Nothing)
            }
            "sync" => {
                self.file(args)?.sync_all()?;
                Ok(Reply::Nothing)
            }
            "close" => {
                self.open.remove(&(number(args, 0)? as u32));
                Ok(Reply::Nothing)
            }
            "mkdir" => {
                let mut builder = DirBuilder::new();
                builder.mode(number(args, 1)? as u32 & 0o777);
                self.dir.create_dir_with(path(args, 0)?, &builder)?;
                Ok(Reply::Nothing)
            }
            "remove" => {
                let relative = path(args, 0)?;
                if args.get(1).and_then(Json::as_bool).ok_or_else(invalid)? {
                    self.dir.remove_dir(relative)?;
                } else {
                    self.dir.remove_file(relative)?;
                }
                Ok(Reply::Nothing)
            }
            "rename" => {
                self.dir.rename(path(args, 0)?, &self.dir, path(args, 1)?)?;
                Ok(Reply::Nothing)
            }
            "statfs" => Ok(Reply::Json(statfs(&self.dir)?)),
            _ => Err(invalid()),
        }
    }

    fn file(&self, args: &[Json]) -> io::Result<&File> {
        self.open
            .get(&(number(args, 0)? as u32))
            .ok_or_else(|| io::Error::from_raw_os_error(libc::EBADF))
    }
}

fn path(args: &[Json], index: usize) -> io::Result<&Path> {
    let path = args.get(index).and_then(Json::as_str).ok_or_else(invalid)?;
    let relative = path.strip_prefix('/').ok_or_else(invalid)?;
    if relative.is_empty() {
        return Ok(Path::new("."));
    }
    let relative = Path::new(relative);
    if relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        Ok(relative)
    } else {
        Err(invalid())
    }
}

fn number(args: &[Json], index: usize) -> io::Result<u64> {
    args.get(index).and_then(Json::as_u64).ok_or_else(invalid)
}

fn invalid() -> io::Error {
    io::Error::from_raw_os_error(libc::EINVAL)
}

fn attributes(meta: &Metadata) -> io::Result<Json> {
    let kind = if meta.is_dir() {
        "dir"
    } else if meta.is_file() {
        "file"
    } else {
        return Err(io::ErrorKind::Unsupported.into());
    };
    let millis =
        |seconds: i64, nanos: i64| (seconds as f64 * 1000.0) + (nanos as f64 / 1_000_000.0);
    Ok(json!({
        "type": kind, "mode": meta.mode() & 0o777, "size": meta.len(), "ino": meta.ino().to_string(),
        "nlink": meta.nlink(), "atimeMs": millis(meta.atime(), meta.atime_nsec()),
        "mtimeMs": millis(meta.mtime(), meta.mtime_nsec()), "ctimeMs": millis(meta.ctime(), meta.ctime_nsec())
    }))
}

fn apply_attrs(file: &File, attr: &Json) -> io::Result<()> {
    for owner in ["uid", "gid"] {
        if attr
            .get(owner)
            .and_then(Json::as_u64)
            .is_some_and(|owner| owner != 1000)
        {
            return Err(io::Error::from_raw_os_error(libc::EPERM));
        }
    }
    if let Some(size) = attr.get("size").and_then(Json::as_u64) {
        file.set_len(size)?;
    }
    if let Some(mode) = attr.get("mode").and_then(Json::as_u64) {
        file.set_permissions(Permissions::from_mode(mode as u32 & 0o777))?;
    }
    if attr.get("atimeMs").is_some() || attr.get("mtimeMs").is_some() {
        let times = ["atimeMs", "mtimeMs"].map(|key| {
            if let Some(ms) = attr.get(key).and_then(Json::as_f64) {
                libc::timespec {
                    tv_sec: (ms / 1000.0).floor() as libc::time_t,
                    tv_nsec: (ms.rem_euclid(1000.0) * 1_000_000.0) as libc::c_long,
                }
            } else {
                libc::timespec {
                    tv_sec: 0,
                    tv_nsec: libc::UTIME_OMIT as libc::c_long,
                }
            }
        });
        // The descriptor and the two timestamp records stay live during futimens().
        if unsafe { libc::futimens(file.as_raw_fd(), times.as_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn statfs(dir: &Dir) -> io::Result<Json> {
    let mut out = MaybeUninit::<libc::statvfs>::uninit();
    // fstatvfs initializes out only on success.
    if unsafe { libc::fstatvfs(dir.as_raw_fd(), out.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let stat = unsafe { out.assume_init() };
    Ok(
        json!({"bsize": stat.f_frsize, "blocks": stat.f_blocks, "bfree": stat.f_bfree,
              "bavail": stat.f_bavail, "files": stat.f_files, "ffree": stat.f_ffree,
              "namelen": stat.f_namemax}),
    )
}

fn errno(error: &io::Error) -> &'static str {
    match error.raw_os_error() {
        Some(libc::EPERM) => "EPERM",
        Some(libc::ENOENT) => "ENOENT",
        Some(libc::EBADF) => "EBADF",
        Some(libc::EACCES) => "EACCES",
        Some(libc::EBUSY) => "EBUSY",
        Some(libc::EEXIST) => "EEXIST",
        Some(libc::EXDEV) => "EXDEV",
        Some(libc::ENOTDIR) => "ENOTDIR",
        Some(libc::EISDIR) => "EISDIR",
        Some(libc::EINVAL) => "EINVAL",
        Some(libc::EMFILE) => "EMFILE",
        Some(libc::EFBIG) => "EFBIG",
        Some(libc::ENOSPC) => "ENOSPC",
        Some(libc::EROFS) => "EROFS",
        Some(libc::ENAMETOOLONG) => "ENAMETOOLONG",
        Some(libc::ENOTEMPTY) => "ENOTEMPTY",
        Some(libc::ELOOP) => "ELOOP",
        Some(libc::EOVERFLOW) => "EOVERFLOW",
        _ if error.kind() == io::ErrorKind::Unsupported => "EOPNOTSUPP",
        _ => "EIO",
    }
}
