#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 The Unkernel contributors

import argparse
import gzip
import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request

RELEASE = "v0.2.0-261127-3b71fa5"
ANDROID_KERNEL = Path(__file__).resolve().parent / "kernel/unkernel-android.wasm.gz"
ASSETS = {
    "alpine.erofs": "2b4d5ce3a4eaec57d772bce26d15647b1fd9fd48d52eeb2563b3a1bd66735115",
    "debian.erofs": "18e863fd85a63b26f1b017ad76f560f169e8dde74619f0378f72bfaae22db30d",
}
BINARYEN = "version_133"
BINARYEN_HASHES = {
    "x86_64": "2dc9c7813f5375db93d96ead4b78222fcc3e2677bbb832297af4797782a37489",
    "aarch64": "89c07ea56faf38d0fbecf36ca8ec0721756716185f265b568e133d427f299bf8",
}
STREAMS_VERSION = "4.2.0"
STREAMS_SHA256 = "b9114db178bc4217c40da0372d5fc4a7e503396819190d39757afec293adb1a5"
STACK_MEMORY = b"__kw_asyncify_memory"


def verified_download(url, path, expected):
    def valid(file):
        if not file.is_file():
            return False
        with file.open("rb") as stream:
            return hashlib.file_digest(stream, "sha256").hexdigest() == expected

    if valid(path):
        return path
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as temporary:
        partial = Path(temporary.name)
    try:
        with urllib.request.urlopen(url, timeout=90) as response, partial.open("wb") as out:
            shutil.copyfileobj(response, out)
        if not valid(partial):
            raise ValueError(f"SHA-256 mismatch for {url}")
        partial.replace(path)
    finally:
        partial.unlink(missing_ok=True)
    return path


def binaryen(cache):
    custom = os.environ.get("WASM_OPT")
    if custom:
        return custom
    arch = platform.machine()
    if platform.system() != "Linux" or arch not in BINARYEN_HASHES:
        raise ValueError(f"Set WASM_OPT to Binaryen {BINARYEN.removeprefix('version_')}'s wasm-opt")
    name = f"binaryen-{BINARYEN}-{arch}-linux.tar.gz"
    archive = verified_download(
        f"https://github.com/WebAssembly/binaryen/releases/download/{BINARYEN}/{name}",
        cache / name, BINARYEN_HASHES[arch],
    )
    tool = cache / f"wasm-opt-{BINARYEN}-{arch}"
    if not tool.exists():
        with tempfile.TemporaryDirectory(dir=cache) as temp:
            extracted = Path(temp) / "wasm-opt"
            with tarfile.open(archive) as package, extracted.open("wb") as out:
                with package.extractfile(f"binaryen-{BINARYEN}/bin/wasm-opt") as stream:
                    shutil.copyfileobj(stream, out)
            extracted.chmod(0o755)
            extracted.replace(tool)
    return str(tool)


def prepare_streams(cache, out):
    name = f"web-streams-polyfill-{STREAMS_VERSION}.tgz"
    prefix = "https://registry.npmjs.org/web-streams-polyfill/-"
    archive = verified_download(f"{prefix}/{name}", cache / name, STREAMS_SHA256)
    with tarfile.open(archive) as package:
        for member, filename in (("package/dist/polyfill.js", "streams.js"),
                                 ("package/LICENSE", "streams-LICENSE.txt")):
            with package.extractfile(member) as source, (out / filename).open("wb") as target:
                shutil.copyfileobj(source, target)


def uleb(data, offset):
    value = 0
    for shift in range(0, 35, 7):
        byte = data[offset]
        offset += 1
        value |= (byte & 127) << shift
        if byte < 128:
            return value, offset
    raise ValueError("Invalid WebAssembly section length")


def encode_uleb(value):
    data = bytearray()
    while value >= 128:
        data.append((value & 127) | 128)
        value >>= 7
    data.append(value)
    return data


def section(kind, body):
    return bytes([kind]) + encode_uleb(len(body)) + body


def adapt_kernel(wasm):
    # The UP kernel imports env.memory at index 0. Its memory.size sets
    # Linux's RAM boundary, so give Asyncify a separate, host-only memory.
    if not wasm.startswith(b"\x00asm\x01\x00\x00\x00"):
        raise ValueError("Expected a core WebAssembly module")
    out = bytearray(wasm[:8])
    metadata = bytearray(wasm[:8])
    boot_sections = {b"unkernel.initrd", b"unkernel.cmdline", b"unkernel.datadisk"}
    offset = 8
    inserted_memory = False
    exported_memory = False
    while offset < len(wasm):
        kind = wasm[offset]
        size, start = uleb(wasm, offset + 1)
        end = start + size
        if end > len(wasm):
            raise ValueError("Truncated WebAssembly section")
        if kind == 0:
            name_len, name_start = uleb(wasm, start)
            name = wasm[name_start:name_start + name_len]
            if name in boot_sections:
                metadata += wasm[offset:end]
                boot_sections.remove(name)
        if kind == 5:
            raise ValueError("Expected the UP kernel with imported memory")
        if kind and kind >= 6 and not inserted_memory:
            out += section(5, b"\x01\x01\x08\x08")  # One memory, min=max=8 pages.
            inserted_memory = True
        if kind == 7:
            count, exports = uleb(wasm, start)
            item = encode_uleb(len(STACK_MEMORY)) + STACK_MEMORY + b"\x02\x01"
            out += section(7, encode_uleb(count + 1) + wasm[exports:end] + item)
            exported_memory = True
        else:
            out += wasm[offset:end]
        offset = end
    if not exported_memory:
        raise ValueError("Kernel has no WebAssembly exports")
    if boot_sections:
        raise ValueError(f"Missing kernel boot sections: {boot_sections!r}")
    return out, metadata


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--kernel", type=Path)
    parser.add_argument("--alpine", type=Path)
    parser.add_argument("--debian", type=Path)
    args = parser.parse_args()
    out, cache = args.out.resolve(), args.cache.resolve()
    out.mkdir(parents=True, exist_ok=True)
    cache.mkdir(parents=True, exist_ok=True)
    release = f"https://github.com/pithings/unkernel/releases/download/{RELEASE}"

    def asset(name):
        return verified_download(f"{release}/{name}", cache / name, ASSETS[name])

    alpine = args.alpine or asset("alpine.erofs")
    debian = args.debian or asset("debian.erofs")
    with tempfile.TemporaryDirectory(dir=out) as temp:
        temp = Path(temp)
        source = temp / "with-stack-memory.wasm"
        bundle = args.kernel.read_bytes() if args.kernel else gzip.decompress(ANDROID_KERNEL.read_bytes())
        source_wasm, metadata = adapt_kernel(bundle)
        source.write_bytes(source_wasm)
        (temp / "boot.wasm").write_bytes(metadata)
        prepare_streams(cache, temp)
        compiled = temp / "kernel.wasm"
        subprocess.run([
            binaryen(cache), str(source), "--enable-multimemory", "--asyncify",
            "--pass-arg=asyncify-imports@unkernel.wasm_switch_to",
            "--pass-arg=asyncify-memory@" + STACK_MEMORY.decode(),
            "-O1", "-o", str(compiled),
        ], check=True)
        shutil.copyfile(alpine, temp / "alpine.erofs")
        shutil.copyfile(debian, temp / "debian.erofs")
        digest = hashlib.sha256()
        for file in (temp / "boot.wasm", temp / "alpine.erofs", temp / "debian.erofs", temp / "streams.js"):
            with file.open("rb") as stream:
                digest.update(hashlib.file_digest(stream, "sha256").digest())
        (temp / "asset-id").write_text(digest.hexdigest()[:32] + "\n", encoding="ascii")
        compiled.replace(out / compiled.name)
        (temp / "alpine.erofs").replace(out / "alpine.erofs")
        (temp / "debian.erofs").replace(out / "debian.erofs")
        (temp / "boot.wasm").replace(out / "boot.wasm")
        (temp / "streams.js").replace(out / "streams.js")
        (temp / "streams-LICENSE.txt").replace(out / "streams-LICENSE.txt")
        (temp / "asset-id").replace(out / "asset-id")


if __name__ == "__main__":
    main()
