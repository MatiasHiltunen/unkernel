// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import java.io.IOException;

final class NativeVm {
    static {
        System.loadLibrary("unkernel_android");
    }

    static native long create();
    static native int run(long session, String assets, String distroImage, String dataDisk, String cache, String kernelDigest,
                          String sharedFolder, int memoryMiB);
    static native void transferDisk(String dataDisk, int descriptor, boolean restore, DiskTransfer state)
            throws IOException;
    static native byte[] read(long session);
    static native void write(long session, byte[] input);
    static native void resize(long session, int columns, int rows);
    static native void stop(long session);
    static native void powerOff(long session);
    static native void destroy(long session);
    static native long frame(long session, int[] pixels);
    static native void pointer(long session, int x, int y, int button);
    static native void key(long session, int code, boolean down);
    static native byte[] readAudio(long session);

    private NativeVm() {}
}
