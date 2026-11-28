// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;

import com.termux.terminal.TerminalEmulator;
import com.termux.terminal.TerminalOutput;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.Arrays;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Semaphore;

final class VmSession extends TerminalOutput {
    interface Listener {
        void changed();
    }

    private final Context context;
    private final Handler ui = new Handler(Looper.getMainLooper());
    private Listener listener;
    private long handle;
    private int columns = 80;
    private int rows = 24;
    private int cellWidth = 8;
    private int cellHeight = 16;
    private String status = "Stopped";
    private boolean stopping;
    private boolean booting;
    private TerminalEmulator terminal;

    VmSession(Context context) {
        this.context = context.getApplicationContext();
        terminal = newTerminal();
    }

    TerminalEmulator terminal() { return terminal; }
    String status() { return status; }
    boolean active() { return handle != 0; }
    boolean stopping() { return stopping; }

    void setListener(Listener listener) {
        this.listener = listener;
    }

    private TerminalEmulator newTerminal() {
        return new TerminalEmulator(this, columns, rows, cellWidth, cellHeight, 2000, null);
    }

    void start() {
        if (active()) return;
        long id = NativeVm.create();
        handle = id;
        terminal = newTerminal();
        NativeVm.resize(id, columns, rows);
        status = "Booting Alpine";
        booting = true;
        stopping = false;
        notifyListener();

        CountDownLatch finished = new CountDownLatch(1);
        // Written before finished.countDown(), then read by the console reader.
        int[] exit = {254};
        Thread worker = new Thread(null, () -> {
            try {
                String abi = switch (System.getProperty("os.arch", "")) {
                    case "aarch64" -> "arm64-v8a";
                    case "x86_64" -> "x86_64";
                    default -> throw new IOException("Unsupported native ABI");
                };
                String digest = assetId("aot/" + abi + ".sha256", 64);
                Path assets = bootAssets(abi, digest);
                Path data = context.getFilesDir().toPath().resolve("kwdata.ext4");
                Path cache = context.getCacheDir().toPath().resolve("wasmtime");
                Files.createDirectories(cache);
                exit[0] = NativeVm.run(id, assets.toString(), data.toString(), cache.toString(), digest,
                        SharedFilesProvider.folder(context).getAbsolutePath());
            } catch (IOException | RuntimeException error) {
                String message = "\r\n[Unkernel] " + error.getMessage() + "\r\n";
                ui.post(() -> append(message.getBytes(StandardCharsets.UTF_8)));
                NativeVm.destroy(id); // Wakes the reader if JNI was never entered.
            } finally {
                finished.countDown();
            }
        }, "unkernel-vm", 4 * 1024 * 1024);

        new Thread(() -> {
            // Limit bytes waiting on the UI. JNI batches the console stream.
            Semaphore pending = new Semaphore(4);
            try {
                for (byte[] bytes; (bytes = NativeVm.read(id)) != null;) {
                    pending.acquireUninterruptibly();
                    byte[] batch = bytes;
                    ui.post(() -> {
                        try {
                            append(batch);
                        } finally {
                            pending.release();
                        }
                    });
                }
                finished.await();
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
                NativeVm.stop(id);
            } finally {
                NativeVm.destroy(id);
                ui.post(() -> onExit(id, exit[0]));
            }
        }, "unkernel-console").start();
        new Thread(() -> GuestAudio.play(id), "unkernel-audio").start();
        worker.start();
    }

    void stop() {
        if (!active() || stopping) return;
        stopping = true;
        status = "Stopping VM";
        NativeVm.stop(handle);
        notifyListener();
    }

    void resize(int columns, int rows, int cellWidth, int cellHeight) {
        if (this.columns == columns && this.rows == rows &&
                this.cellWidth == cellWidth && this.cellHeight == cellHeight) return;
        this.columns = columns;
        this.rows = rows;
        this.cellWidth = cellWidth;
        this.cellHeight = cellHeight;
        terminal.resize(columns, rows, cellWidth, cellHeight);
        if (active()) NativeVm.resize(handle, columns, rows);
    }

    @Override public void write(byte[] data, int offset, int count) {
        if (!active() || stopping) return;
        byte[] input = offset == 0 && count == data.length ? data
                : Arrays.copyOfRange(data, offset, offset + count);
        NativeVm.write(handle, input);
    }

    void send(String keys) {
        byte[] data = keys.getBytes(StandardCharsets.UTF_8);
        write(data, 0, data.length);
    }

    long frame(int[] output) {
        return active() ? NativeVm.frame(handle, output) : -1;
    }

    void pointer(int x, int y, int button) {
        if (active()) NativeVm.pointer(handle, x, y, button);
    }

    void key(int code, boolean down) {
        if (active()) NativeVm.key(handle, code, down);
    }

    private void append(byte[] bytes) {
        if (booting && !stopping) {
            booting = false;
            status = "Running";
        }
        terminal.append(bytes, bytes.length);
        notifyListener();
    }

    private void onExit(long id, int code) {
        if (id != handle) return;
        handle = 0;
        stopping = false;
        booting = false;
        status = switch (code) {
            case 0 -> "Powered off";
            case 1 -> "Halted";
            case 2 -> "Reboot requested";
            case 130 -> "Stopped";
            case 253 -> "Kernel panic";
            default -> "Boot or runtime error";
        };
        notifyListener();
    }

    private void notifyListener() {
        if (listener != null) listener.changed();
    }

    private String assetId(String asset, int length) throws IOException {
        try (BufferedReader reader = new BufferedReader(new InputStreamReader(
                context.getAssets().open(asset), StandardCharsets.US_ASCII))) {
            String value = reader.readLine();
            if (value == null || !value.matches("[0-9a-f]{" + length + "}")) {
                throw new IOException("Invalid boot asset ID");
            }
            return value;
        }
    }

    private Path bootAssets(String abi, String digest) throws IOException {
        String id = assetId("asset-id", 32) + "-" + digest.substring(0, 16);
        Path directory = context.getCacheDir().toPath().resolve("guest-" + id);
        Files.createDirectories(directory);
        extract("boot.wasm", directory.resolve("boot.wasm"));
        extract("streams.js", directory.resolve("streams.js"));
        extract("alpine.erofs", directory.resolve("alpine.erofs"));
        extract("aot/" + abi + ".cwasm", directory.resolve("kernel.cwasm"));
        return directory;
    }

    private void extract(String asset, Path target) throws IOException {
        if (Files.isRegularFile(target)) return;
        Path temporary = Files.createTempFile(target.getParent(), "asset", ".part");
        try (InputStream stream = context.getAssets().open(asset)) {
            Files.copy(stream, temporary, StandardCopyOption.REPLACE_EXISTING);
            Files.move(temporary, target, StandardCopyOption.ATOMIC_MOVE);
        } finally {
            Files.deleteIfExists(temporary);
        }
    }

    // Clipboard actions are initiated from the Android UI.
    @Override public void onCopyTextToClipboard(String text) {}
    @Override public void onPasteTextFromClipboard() {}
    @Override public void onBell() {}
    @Override public void onColorsChanged() {}
    @Override public void titleChanged(String oldTitle, String newTitle) {}
}
