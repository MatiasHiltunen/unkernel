// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.ClipboardManager;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.DocumentsContract;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowInsets;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.TextView;
import android.widget.Toast;

public final class MainActivity extends Activity {
    private static final int CREATE_GUEST_BACKUP = 1;
    private static final int OPEN_GUEST_BACKUP = 2;
    private static final int SURFACE = Color.rgb(22, 29, 27);
    private static final int STROKE = Color.rgb(58, 73, 65);
    private static final int TEXT = Color.rgb(236, 242, 238);
    private static final int SECONDARY = Color.rgb(172, 192, 181);
    private static final int ACCENT = Color.rgb(162, 235, 181);

    private VmSession session;
    private TerminalSurface terminal;
    private TextView status;
    private GuestDisplay display;
    private LinearLayout keys;
    private boolean showingDisplay;
    private boolean diskPickerOpen;
    private Button power;
    private Button control;

    @Override protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        showingDisplay = savedInstanceState != null && savedInstanceState.getBoolean("display");
        diskPickerOpen = savedInstanceState != null && savedInstanceState.getBoolean("diskPicker");
        VmSession retained = (VmSession) getLastNonConfigurationInstance();
        session = retained != null ? retained : new VmSession(this);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(SURFACE);
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            root.setOnApplyWindowInsetsListener((view, windowInsets) -> {
                var padding = windowInsets.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                view.setPadding(padding.left, padding.top, padding.right, padding.bottom);
                return WindowInsets.CONSUMED;
            });
        }

        LinearLayout toolbar = new LinearLayout(this);
        toolbar.setGravity(Gravity.CENTER_VERTICAL);
        toolbar.setPadding(dp(16), dp(7), dp(8), dp(7));

        LinearLayout identity = new LinearLayout(this);
        identity.setOrientation(LinearLayout.VERTICAL);
        TextView title = new TextView(this);
        title.setText(getApplicationInfo().loadLabel(getPackageManager()));
        title.setTextSize(21);
        title.setTextColor(TEXT);
        title.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        identity.addView(title);
        status = new TextView(this);
        status.setTextSize(12);
        status.setTextColor(SECONDARY);
        identity.addView(status);
        toolbar.addView(identity, new LinearLayout.LayoutParams(0, -2, 1));

        power = button("Stop");
        power.setMinWidth(dp(66));
        power.setOnClickListener(view -> {
            if (session.transferringDisk()) session.cancelDiskTransfer();
            else if (session.active()) session.stop();
            else session.start();
        });
        toolbar.addView(power);
        Button menu = button("⋮");
        menu.setContentDescription("Terminal menu");
        menu.setOnClickListener(this::showMenu);
        toolbar.addView(menu);
        root.addView(toolbar);

        terminal = new TerminalSurface(this, session, this::update);
        terminal.setPadding(dp(8), dp(6), dp(6), dp(4));
        FrameLayout surface = new FrameLayout(this);
        display = new GuestDisplay(this, session);
        surface.addView(terminal, new FrameLayout.LayoutParams(-1, -1));
        surface.addView(display, new FrameLayout.LayoutParams(-1, -1));
        root.addView(surface, new LinearLayout.LayoutParams(-1, 0, 1));

        keys = new LinearLayout(this);
        keys.setGravity(Gravity.CENTER_VERTICAL);
        keys.setPadding(dp(3), dp(2), dp(3), dp(2));
        control = button("Ctrl");
        control.setOnClickListener(view -> terminal.toggleControl());
        addKey(keys, control);
        key(keys, "Esc", "Escape", KeyEvent.KEYCODE_ESCAPE);
        key(keys, "Tab", "Tab", KeyEvent.KEYCODE_TAB);
        key(keys, "←", "Left arrow", KeyEvent.KEYCODE_DPAD_LEFT);
        key(keys, "↓", "Down arrow", KeyEvent.KEYCODE_DPAD_DOWN);
        key(keys, "↑", "Up arrow", KeyEvent.KEYCODE_DPAD_UP);
        key(keys, "→", "Right arrow", KeyEvent.KEYCODE_DPAD_RIGHT);
        root.addView(keys);
        setContentView(root);
        showDisplay(showingDisplay);

        session.setListener(this::update);
        if (retained == null && !diskPickerOpen &&
                (savedInstanceState == null || savedInstanceState.getBoolean("startGuest"))) {
            session.start();
        }
        update();
    }

    @Override protected void onSaveInstanceState(Bundle out) {
        out.putBoolean("display", showingDisplay);
        out.putBoolean("diskPicker", diskPickerOpen);
        out.putBoolean("startGuest", session.active());
        super.onSaveInstanceState(out);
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
        new AlertDialog.Builder(this)
                .setTitle("Restore guest disk?")
                .setMessage("Restoring replaces Alpine's files and installed packages with this backup. " +
                            "Back up the current disk first to keep its contents.")
                .setNegativeButton(android.R.string.cancel, null)
                .setPositiveButton("Restore disk", (dialog, button) -> session.transferDisk(document, true))
                .show();
    }

    private void showDisplay(boolean show) {
        showingDisplay = show;
        terminal.setVisibility(show ? View.GONE : View.VISIBLE);
        display.setVisibility(show ? View.VISIBLE : View.GONE);
        keys.setVisibility(show ? View.GONE : View.VISIBLE);
        if (show) {
            if (display.getWindowToken() != null) {
                getSystemService(android.view.inputmethod.InputMethodManager.class)
                        .hideSoftInputFromWindow(display.getWindowToken(), 0);
            }
            display.requestFocus();
        } else {
            terminal.requestFocus();
        }
    }

    @Override public Object onRetainNonConfigurationInstance() {
        return session;
    }

    @Override protected void onDestroy() {
        session.setListener(null);
        if (isFinishing()) {
            session.stop();
            session.cancelDiskTransfer();
        }
        super.onDestroy();
    }

    private void update() {
        status.setText(session.status());
        status.setTextColor(session.active() && !session.stopping() ? ACCENT : SECONDARY);
        power.setText(session.transferringDisk() ? "Cancel" : session.active() ? "Stop" : "Start");
        power.setEnabled(!diskPickerOpen && !session.stopping() && !session.cancelingDiskTransfer());
        control.setSelected(terminal.control());
        terminal.update();
        display.sessionChanged();
    }

    private void showMenu(View anchor) {
        PopupMenu popup = new PopupMenu(this, anchor);
        popup.getMenu().add(showingDisplay ? "Terminal" : "Display").setOnMenuItemClickListener(item -> {
            showDisplay(!showingDisplay);
            return true;
        });
        popup.getMenu().add("Shared files").setOnMenuItemClickListener(item -> {
            openSharedFiles();
            return true;
        });
        popup.getMenu().add("Guest memory").setOnMenuItemClickListener(item -> {
            chooseMemory();
            return true;
        });
        var disk = popup.getMenu().addSubMenu("Guest disk");
        disk.add("Back up disk").setOnMenuItemClickListener(item -> openDiskDocument(false));
        disk.add("Restore disk").setOnMenuItemClickListener(item -> openDiskDocument(true));
        popup.getMenu().add("Show keyboard").setOnMenuItemClickListener(item -> {
            showDisplay(false);
            terminal.showKeyboard();
            return true;
        });
        popup.getMenu().add("Copy screen").setOnMenuItemClickListener(item -> {
            ClipboardManager clipboard = getSystemService(ClipboardManager.class);
            clipboard.setPrimaryClip(ClipData.newPlainText("Unkernel", terminal.screenText()));
            return true;
        });
        popup.getMenu().add("Paste").setOnMenuItemClickListener(item -> {
            ClipboardManager clipboard = getSystemService(ClipboardManager.class);
            ClipData clip = clipboard.getPrimaryClip();
            if (clip != null && clip.getItemCount() != 0) {
                session.terminal().paste(clip.getItemAt(0).coerceToText(this).toString());
            }
            return true;
        });
        popup.show();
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
        new AlertDialog.Builder(this)
                .setTitle("Guest memory for next boot")
                .setSingleChoiceItems(labels, selected, (dialog, index) -> {
                    session.setMemoryChoice(sizes[index]);
                    dialog.dismiss();
                })
                .setNegativeButton(android.R.string.cancel, null)
                .show();
    }

    private boolean openDiskDocument(boolean restore) {
        if (diskPickerOpen || session.transferringDisk()) return true;
        if (session.active()) {
            Toast.makeText(this, "Run poweroff in Alpine before working with its disk",
                           Toast.LENGTH_LONG).show();
            return true;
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
        return true;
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

    private Button button(String label) {
        Button button = new Button(this, null, android.R.attr.borderlessButtonStyle);
        button.setText(label);
        button.setTextColor(ACCENT);
        button.setTextSize(13);
        button.setAllCaps(false);
        button.setMinWidth(dp(42));
        button.setMinimumWidth(0);
        button.setPadding(dp(4), 0, dp(4), 0);
        button.setLayoutParams(new LinearLayout.LayoutParams(-2, dp(48)));
        return button;
    }

    private void key(LinearLayout bar, String label, String name, int code) {
        Button button = button(label);
        button.setContentDescription(name);
        button.setOnClickListener(view -> terminal.sendKey(code));
        addKey(bar, button);
    }

    private void addKey(LinearLayout bar, Button button) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(0, dp(48), 1);
        params.setMargins(dp(2), 0, dp(2), 0);
        GradientDrawable tile = new GradientDrawable();
        tile.setCornerRadius(dp(6));
        tile.setColor(new ColorStateList(new int[][] {{android.R.attr.state_selected}, {}},
                new int[] {Color.rgb(42, 71, 54), SURFACE}));
        tile.setStroke(dp(1), STROKE);
        button.setBackground(new android.graphics.drawable.RippleDrawable(
                ColorStateList.valueOf(Color.rgb(58, 89, 68)), tile, null));
        bar.addView(button, params);
    }

    private int dp(float value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }
}
