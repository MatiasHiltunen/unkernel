// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import android.app.ActivityManager;
import android.content.Context;
import android.content.SharedPreferences;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.widget.Toast;

import com.termux.terminal.TerminalColors;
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
import java.util.Properties;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Semaphore;

final class VmSession extends TerminalOutput {
    static final int[] MEMORY_CHOICES = {0, 128, 256, 512, 768, 1024, 1536, 2048, 2560, 3072, 3584, 4096};
    private static final String MEMORY_KEY = "guest_ram_mib";
    private static final String DISTRO_KEY = "guest_distribution";
    private static final long MIB = 1024L * 1024L;

    enum Distro {
        ALPINE("Alpine Linux", "alpine.erofs"),
        DEBIAN("Debian", "debian.erofs");

        final String label;
        final String image;

        Distro(String label, String image) {
            this.label = label;
            this.image = image;
        }
    }

    static {
        // Match the ANSI palette in web/src/style.css.
        String[] palette = {
            "#333333", "#ff6166", "#45d483", "#f5a524", "#52a8ff", "#c472fb", "#0ac7b4", "#d4d4d4",
            "#737373", "#ff8589", "#7ee2a8", "#ffc96b", "#8ec5ff", "#d9a6fd", "#5fe0d0", "#ffffff"
        };
        Properties colors = new Properties();
        for (int index = 0; index < palette.length; index++) {
            colors.setProperty("color" + index, palette[index]);
        }
        colors.setProperty("foreground", "#ededed");
        colors.setProperty("background", "#000000");
        colors.setProperty("cursor", "#ededed");
        TerminalColors.COLOR_SCHEME.updateWith(colors);
    }

    interface Listener {
        void changed();
    }

    private final Context context;
    private final SharedPreferences preferences;
    private final Handler ui = new Handler(Looper.getMainLooper());
    private Listener listener;
    private long handle;
    private int columns = 80;
    private int rows = 24;
    private int cellWidth = 8;
    private int cellHeight = 16;
    private int activeMemoryMiB;
    private Distro selectedDistro;
    private Distro activeDistro;
    private String status = "Stopped";
    private boolean stopping;
    private boolean booting;
    private DiskTransfer diskTransfer;
    private TerminalEmulator terminal;

    VmSession(Context context) {
        this.context = context.getApplicationContext();
        preferences = this.context.getSharedPreferences("vm", Context.MODE_PRIVATE);
        selectedDistro = Distro.DEBIAN.name().equals(preferences.getString(DISTRO_KEY, ""))
                ? Distro.DEBIAN : Distro.ALPINE;
        terminal = newTerminal();
    }

    TerminalEmulator terminal() { return terminal; }
    String status() {
        if (diskTransfer != null) return diskTransfer.label();
        if (switching() && !stopping) return "Switching to " + selectedDistro.label;
        return active() ? status + " · " + activeMemoryMiB + " MiB" : status;
    }
    Distro selectedDistro() { return selectedDistro; }
    Distro guestDistro() { return active() ? activeDistro : selectedDistro; }
    boolean switching() { return active() && activeDistro != selectedDistro; }
    boolean active() { return handle != 0; }
    boolean stopping() { return stopping; }
    boolean booting() { return booting; }
    boolean transferringDisk() { return diskTransfer != null; }
    boolean cancelingDiskTransfer() { return diskTransfer != null && diskTransfer.canceled(); }

    int memoryChoice() {
        int saved = preferences.getInt(MEMORY_KEY, 0);
        for (int size : MEMORY_CHOICES) {
            if (size == saved) return saved;
        }
        return 0;
    }

    void setMemoryChoice(int size) {
        preferences.edit().putInt(MEMORY_KEY, size).apply();
    }

    void switchDistro(Distro distro) {
        if (transferringDisk() || stopping || switching()) return;
        selectedDistro = distro;
        preferences.edit().putString(DISTRO_KEY, distro.name()).apply();
        if (!active()) {
            start();
        } else if (switching()) {
            NativeVm.powerOff(handle);
            notifyListener();
        }
    }

    int automaticMemory() {
        ActivityManager manager = context.getSystemService(ActivityManager.class);
        if (manager == null) return 128;
        ActivityManager.MemoryInfo memory = new ActivityManager.MemoryInfo();
        manager.getMemoryInfo(memory);
        if (memory.lowMemory) return 128;
        // Leave room for Android, Wasmtime and device bridges outside guest RAM.
        long reserve = Math.max(384 * MIB, memory.totalMem / 8);
        long budget = Math.min(memory.totalMem / 2, memory.availMem - memory.threshold - reserve);
        if (manager.isLowRamDevice()) budget = Math.min(budget, 512 * MIB);
        for (int index = MEMORY_CHOICES.length - 1; index > 1; index--) {
            int size = MEMORY_CHOICES[index];
            if (size * MIB <= budget) return size;
        }
        return 128;
    }

    void setListener(Listener listener) {
        this.listener = listener;
    }

    private TerminalEmulator newTerminal() {
        return new TerminalEmulator(this, columns, rows, cellWidth, cellHeight, 2000, null);
    }

    void start() {
        if (active() || transferringDisk()) return;
        int size = memoryChoice();
        int memoryMiB = size == 0 ? automaticMemory() : size;
        long id = NativeVm.create();
        handle = id;
        Distro distro = selectedDistro;
        activeDistro = distro;
        activeMemoryMiB = memoryMiB;
        terminal = newTerminal();
        NativeVm.resize(id, columns, rows);
        status = "Booting " + distro.label;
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
                Path assets = bootAssets(abi, digest, distro);
                Path data = dataDisk();
                Path cache = context.getCacheDir().toPath().resolve("wasmtime");
                Files.createDirectories(cache);
                exit[0] = NativeVm.run(id, assets.toString(), assets.resolve(distro.image).toString(),
                        data.toString(), cache.toString(), digest,
                        SharedFilesProvider.folder(context).getAbsolutePath(), memoryMiB);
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

    void transferDisk(Uri document, boolean restore) {
        if (active() || transferringDisk()) return;
        DiskTransfer transfer = new DiskTransfer(restore, ui, this::notifyListener);
        diskTransfer = transfer;
        notifyListener();
        new Thread(() -> {
            var resolver = context.getContentResolver();
            String completed;
            String detail = null;
            try {
                transfer.copy(resolver, dataDisk(), document);
                completed = restore ? "Guest disk restored" : "Guest backup saved";
            } catch (IOException | RuntimeException error) {
                transfer.discardPartialBackup(resolver, document);
                if (transfer.canceled()) {
                    completed = "Disk transfer canceled";
                } else {
                    completed = restore ? "Restore failed" : "Backup failed";
                    detail = error.getMessage();
                }
            }
            String outcome = completed;
            String message = detail;
            ui.post(() -> {
                diskTransfer = null;
                status = outcome;
                if (message != null) Toast.makeText(context, message, Toast.LENGTH_LONG).show();
                notifyListener();
            });
        }, "unkernel-disk-transfer").start();
    }

    void cancelDiskTransfer() {
        if (diskTransfer == null || diskTransfer.canceled()) return;
        diskTransfer.cancel();
        notifyListener();
    }

    private Path dataDisk() {
        return context.getFilesDir().toPath().resolve("kwdata.ext4");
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
        boolean restart = switching() && !stopping && (code == 0 || code == 2);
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
        if (restart) start();
        else notifyListener();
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

    private Path bootAssets(String abi, String digest, Distro distro) throws IOException {
        String id = assetId("asset-id", 32) + "-" + digest.substring(0, 16);
        Path directory = context.getCacheDir().toPath().resolve("guest-" + id);
        Files.createDirectories(directory);
        extract("boot.wasm", directory.resolve("boot.wasm"));
        extract("streams.js", directory.resolve("streams.js"));
        extract(distro.image, directory.resolve(distro.image));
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
