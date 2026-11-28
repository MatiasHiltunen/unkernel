// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import static dev.unkernel.android.DesktopStyle.*;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.graphics.Rect;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.DocumentsContract;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowInsets;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.HorizontalScrollView;
import android.widget.ImageButton;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import dev.unkernel.android.DesktopShell.Pane;
import dev.unkernel.android.DesktopShell.Wallpaper;

public final class MainActivity extends Activity {
    private static final int CREATE_GUEST_BACKUP = 1;
    private static final int OPEN_GUEST_BACKUP = 2;

    private DesktopStyle style;
    private SharedPreferences desktopPreferences;
    private DesktopShell desktop;
    private VmSession session;
    private TerminalSurface terminal;
    private GuestDisplay display;
    private Button controlKey;
    private TextView settingsMemory;
    private TextView settingsDistro;
    private TextView systemDistro;
    private TextView systemMemory;
    private TextView systemStatus;
    private LinearLayout guestSettings;
    private LinearLayout desktopSettings;
    private Button guestTab;
    private Button desktopTab;
    private boolean showDesktopSettings;
    private boolean diskPickerOpen;
    private AlertDialog guestDialog;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        style = new DesktopStyle(this);
        desktopPreferences = getSharedPreferences("desktop", MODE_PRIVATE);
        diskPickerOpen = saved != null && saved.getBoolean("diskPicker");
        showDesktopSettings = saved != null && saved.getBoolean("desktopSettings");
        VmSession retained = (VmSession) getLastNonConfigurationInstance();
        session = retained != null ? retained : new VmSession(this);

        terminal = new TerminalSurface(this, session, style.mono,
                () -> controlKey.setSelected(terminal.control()));
        terminal.setPadding(dp(8), dp(5), dp(4), dp(4));
        display = new GuestDisplay(this, session);
        desktop = new DesktopShell(this, style, keyBar(), this::focusWindow, this::openSharedFiles,
                this::power);
        desktop.setWallpaper(wallpaper());

        ImageButton keyboard = style.icon(R.drawable.ic_desktop_keyboard, "Terminal keyboard", 12);
        keyboard.setOnClickListener(view -> {
            if (desktop.imeVisible()) hideKeyboard();
            else terminal.showKeyboard();
        });
        ImageButton terminalMenu = style.icon(R.drawable.ic_desktop_more, "Terminal menu", 12);
        terminalMenu.setOnClickListener(this::showTerminalMenu);
        desktop.addWindow(Pane.TERMINAL, terminal, keyboard, terminalMenu);
        desktop.addWindow(Pane.DISPLAY, display);
        desktop.addWindow(Pane.SETTINGS, settings());
        desktop.addWindow(Pane.SYSTEM, systemInfo());

        applyInsets();
        setContentView(desktop);
        desktop.restore(saved);
        refreshMemory();
        session.setListener(this::update);
        if (retained == null && !diskPickerOpen &&
                (saved == null || saved.getBoolean("startGuest"))) {
            session.start();
        }
        update();
    }

    private void applyInsets() {
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            desktop.setOnApplyWindowInsetsListener((view, windowInsets) -> {
                var padding = windowInsets.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                view.setPadding(padding.left, padding.top, padding.right, padding.bottom);
                desktop.setImeVisible(windowInsets.isVisible(WindowInsets.Type.ime()));
                return WindowInsets.CONSUMED;
            });
        } else {
            Rect visible = new Rect();
            desktop.getViewTreeObserver().addOnGlobalLayoutListener(() -> {
                desktop.getWindowVisibleDisplayFrame(visible);
                desktop.setImeVisible(desktop.getRootView().getHeight() - visible.bottom > dp(92));
            });
        }
    }

    @Override protected void onSaveInstanceState(Bundle out) {
        desktop.save(out);
        out.putBoolean("desktopSettings", showDesktopSettings);
        out.putBoolean("diskPicker", diskPickerOpen);
        out.putBoolean("startGuest", session.active());
        super.onSaveInstanceState(out);
    }

    @Override public Object onRetainNonConfigurationInstance() {
        return session;
    }

    @Override protected void onDestroy() {
        desktop.dismissOverlays();
        if (guestDialog != null) guestDialog.dismiss();
        session.setListener(null);
        if (isFinishing()) {
            session.stop();
            session.cancelDiskTransfer();
        }
        super.onDestroy();
    }

    private void focusWindow(Pane pane) {
        if (pane != Pane.TERMINAL) hideKeyboard();
        if (pane == Pane.TERMINAL) terminal.requestFocus();
        else if (pane == Pane.DISPLAY) display.requestFocus();
        else desktop.requestFocus();
    }

    private void hideKeyboard() {
        if (desktop.getWindowToken() != null) {
            getSystemService(InputMethodManager.class).hideSoftInputFromWindow(desktop.getWindowToken(), 0);
        }
    }

    private void power() {
        if (session.transferringDisk()) session.cancelDiskTransfer();
        else if (session.active()) session.stop();
        else session.start();
    }

    private void update() {
        String state = session.status();
        int color = session.stopping() || session.booting() || session.switching() || session.transferringDisk() ? AMBER
                : session.active() ? GREEN : FAINT;
        String action = session.transferringDisk() ? "Cancel" : session.active() ? "Stop" : "Start";
        desktop.updateGuest(state, color, action,
                !diskPickerOpen && !session.stopping() && !session.cancelingDiskTransfer());
        if (!state.contentEquals(systemStatus.getText())) {
            systemStatus.setText(state);
            systemStatus.setTextColor(color == FAINT ? MUTED : color);
        }
        String selected = session.selectedDistro().label;
        if (!selected.contentEquals(settingsDistro.getText())) settingsDistro.setText(selected);
        String guest = session.guestDistro().label + " · aarch64";
        if (!guest.contentEquals(systemDistro.getText())) systemDistro.setText(guest);
        terminal.update();
        display.sessionChanged();
    }

    private LinearLayout settings() {
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        LinearLayout tabs = new LinearLayout(this);
        tabs.setPadding(dp(12), dp(9), dp(12), dp(4));
        guestTab = style.button("Guest");
        guestTab.setOnClickListener(view -> selectSettings(false));
        LinearLayout.LayoutParams first = new LinearLayout.LayoutParams(0, dp(44), 1);
        first.rightMargin = dp(6);
        tabs.addView(guestTab, first);
        desktopTab = style.button("Desktop");
        desktopTab.setOnClickListener(view -> selectSettings(true));
        tabs.addView(desktopTab, new LinearLayout.LayoutParams(0, dp(44), 1));
        panel.addView(tabs);

        guestSettings = pageContent();
        LinearLayout memory = section(guestSettings, "Virtual machine");
        settingsDistro = row(memory, "Distribution", "", this::chooseDistro);
        settingsMemory = row(memory, "Guest memory", "", this::chooseMemory);
        LinearLayout storage = section(guestSettings, "Storage");
        row(storage, "Shared files", "/mnt/android", this::openSharedFiles);
        row(storage, "Back up disk", null, () -> openDiskDocument(false));
        row(storage, "Restore disk", null, () -> openDiskDocument(true));

        desktopSettings = pageContent();
        LinearLayout wallpapers = section(desktopSettings, "Wallpaper");
        Wallpaper selected = wallpaper();
        for (Wallpaper wallpaper : Wallpaper.values()) {
            TextView name = row(wallpapers, wallpaper.label, null, null);
            LinearLayout item = (LinearLayout) name.getParent();
            View swatch = new View(this);
            swatch.setBackground(style.tile(wallpaper.colors[0], wallpaper.colors[2], 5));
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(dp(30), dp(22));
            params.rightMargin = dp(11);
            item.addView(swatch, 0, params);
            item.setBackground(style.touch(0, 7, 0));
            item.setSelected(wallpaper == selected);
            item.setFocusable(true);
            item.setOnClickListener(view -> {
                desktopPreferences.edit().putString("wallpaper", wallpaper.name()).apply();
                desktop.setWallpaper(wallpaper);
                for (int index = 0; index < wallpapers.getChildCount(); index++) {
                    View child = wallpapers.getChildAt(index);
                    child.setSelected(child == item);
                }
            });
        }
        addPage(panel, guestSettings);
        addPage(panel, desktopSettings);
        selectSettings(showDesktopSettings);
        return panel;
    }

    private void selectSettings(boolean showDesktop) {
        showDesktopSettings = showDesktop;
        guestTab.setSelected(!showDesktop);
        desktopTab.setSelected(showDesktop);
        ((View) guestSettings.getParent()).setVisibility(showDesktop ? View.GONE : View.VISIBLE);
        ((View) desktopSettings.getParent()).setVisibility(showDesktop ? View.VISIBLE : View.GONE);
    }

    private Wallpaper wallpaper() {
        try {
            return Wallpaper.valueOf(desktopPreferences.getString("wallpaper", Wallpaper.MIDNIGHT.name()));
        } catch (IllegalArgumentException invalid) {
            return Wallpaper.MIDNIGHT;
        }
    }

    private View systemInfo() {
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        LinearLayout content = pageContent();
        LinearLayout guest = section(content, "Virtual machine");
        systemStatus = row(guest, "Status", "", null);
        systemDistro = row(guest, "Guest", "", null);
        row(guest, "Runtime", "Wasmtime", null);
        systemMemory = row(guest, "Memory for next boot", "", null);
        LinearLayout host = section(content, "Host");
        row(host, "Android", Build.VERSION.RELEASE, null);
        row(host, "Host ABI", Build.SUPPORTED_ABIS[0], null);
        row(host, getApplicationInfo().loadLabel(getPackageManager()).toString(), version(), null);
        addPage(panel, content);
        return panel;
    }

    private String version() {
        try {
            return getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
        } catch (PackageManager.NameNotFoundException unavailable) {
            return "";
        }
    }

    private LinearLayout pageContent() {
        LinearLayout content = new LinearLayout(this);
        content.setOrientation(LinearLayout.VERTICAL);
        content.setPadding(dp(12), dp(10), dp(12), dp(14));
        return content;
    }

    private void addPage(LinearLayout panel, LinearLayout content) {
        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.addView(content);
        panel.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
    }

    private LinearLayout section(LinearLayout page, String title) {
        TextView name = style.title(title, 13);
        name.setTextColor(MUTED);
        LinearLayout.LayoutParams heading = new LinearLayout.LayoutParams(-1, -2);
        heading.setMargins(dp(3), page.getChildCount() == 0 ? 0 : dp(15), 0, dp(7));
        page.addView(name, heading);

        LinearLayout group = new LinearLayout(this);
        group.setOrientation(LinearLayout.VERTICAL);
        group.setPadding(dp(1), dp(1), dp(1), dp(1));
        group.setBackground(style.panel(INACTIVE, 9, LINE));
        group.setClipToOutline(true);
        page.addView(group, new LinearLayout.LayoutParams(-1, -2));
        return group;
    }

    private TextView row(LinearLayout group, String label, String value, Runnable action) {
        if (group.getChildCount() > 0) {
            View line = new View(this);
            line.setBackgroundColor(LINE);
            group.addView(line, new LinearLayout.LayoutParams(-1, dp(1)));
        }
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(dp(49));
        row.setPadding(dp(10), dp(9), dp(10), dp(9));
        TextView name = style.label(label, 14, TEXT);
        row.addView(name, new LinearLayout.LayoutParams(0, -2, 1));
        TextView detail = name;
        if (value != null) {
            detail = style.label(value, 13, MUTED);
            detail.setMaxWidth(dp(175));
            detail.setGravity(Gravity.END);
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-2, -2);
            params.leftMargin = dp(8);
            row.addView(detail, params);
        }
        if (action != null) {
            row.setBackground(style.touch(0, 7, 0));
            row.setFocusable(true);
            row.setOnClickListener(view -> action.run());
        }
        group.addView(row, new LinearLayout.LayoutParams(-1, -2));
        return detail;
    }

    private View keyBar() {
        HorizontalScrollView scroll = new HorizontalScrollView(this);
        scroll.setHorizontalScrollBarEnabled(false);
        scroll.setBackgroundColor(TITLE);
        LinearLayout keys = new LinearLayout(this);
        keys.setPadding(dp(4), dp(3), dp(4), dp(3));
        keys.setGravity(Gravity.CENTER_VERTICAL);
        scroll.addView(keys);
        controlKey = key(keys, "Ctrl", "Control", () -> terminal.toggleControl());
        key(keys, "Esc", "Escape", () -> terminal.sendKey(KeyEvent.KEYCODE_ESCAPE));
        key(keys, "Tab", "Tab", () -> terminal.sendKey(KeyEvent.KEYCODE_TAB));
        key(keys, "←", "Left arrow", () -> terminal.sendKey(KeyEvent.KEYCODE_DPAD_LEFT));
        key(keys, "↓", "Down arrow", () -> terminal.sendKey(KeyEvent.KEYCODE_DPAD_DOWN));
        key(keys, "↑", "Up arrow", () -> terminal.sendKey(KeyEvent.KEYCODE_DPAD_UP));
        key(keys, "→", "Right arrow", () -> terminal.sendKey(KeyEvent.KEYCODE_DPAD_RIGHT));
        key(keys, "Ctrl+C", "Control C", () -> terminal.type("c", true));
        for (String symbol : new String[] {"|", "/", "-", "~"}) {
            key(keys, symbol, symbol, () -> terminal.type(symbol, false));
        }
        key(keys, "Paste", "Paste", this::paste);
        return scroll;
    }

    private Button key(LinearLayout keys, String label, String name, Runnable action) {
        Button button = style.button(label);
        button.setContentDescription(name);
        button.setTypeface(style.mono);
        button.setMinimumWidth(dp(46));
        button.setPadding(dp(6), 0, dp(6), 0);
        button.setOnClickListener(view -> action.run());
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-2, dp(44));
        params.rightMargin = dp(3);
        keys.addView(button, params);
        return button;
    }

    private void showTerminalMenu(View anchor) {
        PopupMenu menu = new PopupMenu(this, anchor);
        menu.getMenu().add(desktop.keysPinned() ? "Unpin extra keys" : "Pin extra keys")
                .setOnMenuItemClickListener(item -> {
                    desktop.toggleKeys();
                    return true;
                });
        menu.getMenu().add("Copy screen").setOnMenuItemClickListener(item -> {
            ClipboardManager clipboard = getSystemService(ClipboardManager.class);
            clipboard.setPrimaryClip(ClipData.newPlainText("Unkernel", terminal.screenText()));
            return true;
        });
        menu.getMenu().add("Paste").setOnMenuItemClickListener(item -> {
            paste();
            return true;
        });
        menu.show();
    }

    private void paste() {
        ClipboardManager clipboard = getSystemService(ClipboardManager.class);
        ClipData clip = clipboard.getPrimaryClip();
        if (clip != null && clip.getItemCount() != 0) {
            CharSequence text = clip.getItemAt(0).coerceToText(this);
            if (text != null) session.terminal().paste(text.toString());
        }
    }

    private void refreshMemory() {
        int choice = session.memoryChoice();
        String label = choice == 0 ? "Automatic (" + session.automaticMemory() + " MiB)"
                : choice + " MiB";
        settingsMemory.setText(label);
        systemMemory.setText(label);
    }

    private void chooseDistro() {
        if (diskPickerOpen || session.transferringDisk() || session.stopping() || session.switching()) return;
        VmSession.Distro[] choices = VmSession.Distro.values();
        String[] names = new String[choices.length];
        for (int i = 0; i < choices.length; i++) names[i] = choices[i].label;
        showGuestDialog(new AlertDialog.Builder(this)
                .setTitle("Linux distribution")
                .setSingleChoiceItems(names, session.selectedDistro().ordinal(), null)
                .setNegativeButton(android.R.string.cancel, null)
                .setPositiveButton(session.active() ? "Switch and restart" : "Start", (dialog, which) -> {
                    int index = ((AlertDialog) dialog).getListView().getCheckedItemPosition();
                    session.switchDistro(choices[index]);
                }));
    }

    private void chooseMemory() {
        int[] sizes = VmSession.MEMORY_CHOICES;
        String[] labels = new String[sizes.length];
        labels[0] = "Automatic (" + session.automaticMemory() + " MiB)";
        int selected = 0;
        int saved = session.memoryChoice();
        for (int index = 1; index < sizes.length; index++) {
            labels[index] = sizes[index] + " MiB";
            if (sizes[index] == saved) selected = index;
        }
        showGuestDialog(new AlertDialog.Builder(this)
                .setTitle("Guest memory for next boot")
                .setSingleChoiceItems(labels, selected, (dialog, index) -> {
                    session.setMemoryChoice(sizes[index]);
                    refreshMemory();
                    dialog.dismiss();
                })
                .setNegativeButton(android.R.string.cancel, null));
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != CREATE_GUEST_BACKUP && request != OPEN_GUEST_BACKUP) return;
        diskPickerOpen = false;
        update();
        if (result != RESULT_OK || data == null || data.getData() == null) return;
        Uri document = data.getData();
        if (request == CREATE_GUEST_BACKUP) {
            session.transferDisk(document, false);
            return;
        }
        showGuestDialog(new AlertDialog.Builder(this)
                .setTitle("Restore guest disk?")
                .setMessage("Restoring replaces both distributions' files and installed packages with this backup. " +
                            "Back up the current disk first to keep its contents.")
                .setNegativeButton(android.R.string.cancel, null)
                .setPositiveButton("Restore disk",
                        (dialog, button) -> session.transferDisk(document, true)));
    }

    private void showGuestDialog(AlertDialog.Builder builder) {
        AlertDialog dialog = builder.create();
        guestDialog = dialog;
        dialog.setOnDismissListener(ignored -> {
            if (guestDialog == dialog) guestDialog = null;
        });
        dialog.show();
    }

    private void openDiskDocument(boolean restore) {
        if (diskPickerOpen || session.transferringDisk()) return;
        if (session.active()) {
            Toast.makeText(this, "Run poweroff in the guest before working with its disk",
                           Toast.LENGTH_LONG).show();
            return;
        }
        Intent picker = new Intent(restore ? Intent.ACTION_OPEN_DOCUMENT : Intent.ACTION_CREATE_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType(restore ? "*/*" : "application/gzip");
        if (!restore) picker.putExtra(Intent.EXTRA_TITLE, "Unkernel-disk.ext4.gz");
        try {
            startActivityForResult(picker, restore ? OPEN_GUEST_BACKUP : CREATE_GUEST_BACKUP);
            diskPickerOpen = true;
            update();
        } catch (ActivityNotFoundException unavailable) {
            Toast.makeText(this, "Android Files is unavailable", Toast.LENGTH_LONG).show();
        }
    }

    private void openSharedFiles() {
        String authority = getPackageName() + ".files";
        Intent open = new Intent(Intent.ACTION_VIEW)
                .setDataAndType(DocumentsContract.buildRootUri(authority, SharedFilesProvider.ROOT),
                                DocumentsContract.Root.MIME_TYPE_ITEM);
        try {
            startActivity(open);
        } catch (ActivityNotFoundException unavailable) {
            Intent browse = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                    .putExtra(DocumentsContract.EXTRA_INITIAL_URI,
                            DocumentsContract.buildDocumentUri(authority, SharedFilesProvider.ROOT));
            try {
                startActivity(browse);
            } catch (ActivityNotFoundException noPicker) {
                CharSequence app = getApplicationInfo().loadLabel(getPackageManager());
                Toast.makeText(this, "Open " + app + " in Android Files", Toast.LENGTH_LONG).show();
            }
        }
    }

    private int dp(float value) {
        return style.dp(value);
    }
}
