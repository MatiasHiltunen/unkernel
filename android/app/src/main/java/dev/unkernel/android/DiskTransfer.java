// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import android.content.ContentResolver;
import android.net.Uri;
import android.os.CancellationSignal;
import android.os.Handler;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.util.Log;

import java.io.IOException;
import java.nio.file.Path;

final class DiskTransfer {
    private static final long MIB = 1024L * 1024L;

    private final boolean restore;
    private final Handler ui;
    private final Runnable changed;
    private final CancellationSignal cancellation = new CancellationSignal();
    private String amount;
    private long lastUpdate;

    DiskTransfer(boolean restore, Handler ui, Runnable changed) {
        this.restore = restore;
        this.ui = ui;
        this.changed = changed;
    }

    String label() {
        if (canceled()) return "Canceling disk transfer";
        String operation = restore ? "Restoring disk" : "Backing up disk";
        return amount == null ? operation : operation + " · " + amount;
    }

    boolean canceled() { return cancellation.isCanceled(); }

    void cancel() { cancellation.cancel(); }

    void copy(ContentResolver resolver, Path disk, Uri uri) throws IOException {
        boolean installed = false;
        try (ParcelFileDescriptor document = resolver.openFileDescriptor(
                uri, restore ? "r" : "wt", cancellation)) {
            if (document == null) throw new IOException("Couldn't open the selected document");
            NativeVm.transferDisk(disk.toString(), document.getFd(), restore, this);
            installed = restore;
            if (!restore) document.checkError();
        } catch (IOException error) {
            if (!installed) throw error;
            Log.w("Unkernel", "Could not close the backup source after restoring the disk", error);
        }
    }

    void discardPartialBackup(ContentResolver resolver, Uri uri) {
        if (restore) return;
        try {
            DocumentsContract.deleteDocument(resolver, uri);
        } catch (IOException | RuntimeException unavailable) {
            // Some document providers leave the unfinished file in place.
        }
    }

    // Invoked by the native worker between chunks.
    boolean advance(long bytes, long size) {
        if (canceled()) return false;
        long now = System.nanoTime();
        if (now - lastUpdate >= 200_000_000L) {
            lastUpdate = now;
            String next = size > 0 ? (bytes * 100 / size) + "%" : (bytes / MIB) + " MiB";
            ui.post(() -> {
                amount = next;
                changed.run();
            });
        }
        return true;
    }
}
