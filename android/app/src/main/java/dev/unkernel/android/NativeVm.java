// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

final class NativeVm {
    static {
        System.loadLibrary("unkernel_android");
    }

    static native long create();
    static native int run(long session, String assets, String dataDisk, String cache, String kernelDigest);
    static native byte[] read(long session);
    static native void write(long session, byte[] input);
    static native void resize(long session, int columns, int rows);
    static native void stop(long session);
    static native void destroy(long session);

    private NativeVm() {}
}
