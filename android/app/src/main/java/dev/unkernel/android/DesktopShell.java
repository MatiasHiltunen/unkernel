// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import static dev.unkernel.android.DesktopStyle.*;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.Dialog;
import android.graphics.Canvas;
import android.graphics.drawable.GradientDrawable;
import android.os.Bundle;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.PopupWindow;
import android.widget.ScrollView;
import android.widget.TextView;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.EnumMap;
import java.util.List;
import java.util.Locale;
import java.util.function.Consumer;

@SuppressLint("ViewConstructor") // The shell is assembled programmatically with its actions.
final class DesktopShell extends LinearLayout {
    enum Pane {
        TERMINAL("Terminal", R.drawable.ic_desktop_terminal, 0xff3f3f46, BLACK, 760, 480),
        DISPLAY("Display", R.drawable.ic_desktop_display, 0xff373c53, 0xff121421, 800, 540),
        SETTINGS("Settings", R.drawable.ic_desktop_settings, 0xff52525b, 0xff18181b, 560, 460),
        SYSTEM("System", R.drawable.ic_desktop_system, 0xff52525b, 0xff18181b, 520, 390);

        final String label;
        final int glyph, top, bottom, width, height;

        Pane(String label, int glyph, int top, int bottom, int width, int height) {
            this.label = label;
            this.glyph = glyph;
            this.top = top;
            this.bottom = bottom;
            this.width = width;
            this.height = height;
        }
    }

    enum Wallpaper {
        MIDNIGHT("Midnight", 0xff1d2c52, 0xff0a1328, 0xff03050b),
        GRAPHITE("Graphite", 0xff2a2a2a, 0xff131313, 0xff050505),
        DUSK("Dusk", 0xff432150, 0xff1e1336, 0xff0a0912),
        BLACK("Black", DesktopStyle.BLACK, DesktopStyle.BLACK, DesktopStyle.BLACK);

        final String label;
        final int[] colors;

        Wallpaper(String label, int... colors) {
            this.label = label;
            this.colors = colors;
        }
    }

    private record LaunchItem(String label, int glyph, int top, int bottom, Runnable action) {}

    private final Activity activity;
    private final DesktopStyle style;
    private final Consumer<Pane> focusChanged;
    private final Runnable openFiles;
    private final Runnable power;
    private final EnumMap<Pane, DesktopWindow> windows = new EnumMap<>(Pane.class);
    private final LinearLayout topBar;
    private final TextView status;
    private final View statusDot;
    private final ImageButton control;
    private final Workspace workspace;
    private final FrameLayout dockArea;
    private final LinearLayout dock;
    private final View dockBorder;
    private final View keyBar;
    private Pane active;
    private boolean compact = true;
    private boolean imeVisible;
    private boolean keysPinned;
    private String guestStatus;
    private int guestColor;
    private String powerLabel;
    private boolean powerEnabled;
    private PopupWindow controlCenter;
    private Dialog launcher;
    private TextView controlStatus;
    private Button controlPower;

    DesktopShell(Activity activity, DesktopStyle style, View keyBar, Consumer<Pane> focusChanged,
                 Runnable openFiles, Runnable power) {
        super(activity);
        this.activity = activity;
        this.style = style;
        this.keyBar = keyBar;
        this.focusChanged = focusChanged;
        this.openFiles = openFiles;
        this.power = power;
        setOrientation(VERTICAL);
        setFocusableInTouchMode(true);
        setWallpaper(Wallpaper.MIDNIGHT);

        topBar = new LinearLayout(activity);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        topBar.setPadding(style.dp(12), 0, style.dp(4), 0);
        topBar.setBackgroundColor(0xe6080808);
        ImageView mark = style.glyph(R.drawable.ic_unkernel, 0);
        topBar.addView(mark, new LayoutParams(style.dp(26), style.dp(26)));
        TextView title = style.title("Unkernel", 14);
        LayoutParams titleParams = new LayoutParams(0, -2, 1);
        titleParams.leftMargin = style.dp(9);
        topBar.addView(title, titleParams);

        statusDot = new View(activity);
        topBar.addView(statusDot, new LayoutParams(style.dp(7), style.dp(7)));
        status = style.title("", 12);
        status.setTextColor(MUTED);
        status.setPadding(style.dp(7), 0, style.dp(4), 0);
        status.setGravity(Gravity.CENTER_VERTICAL);
        status.setMaxWidth(style.dp(210));
        status.setBackground(style.touch(0, 7, 0));
        status.setOnClickListener(view -> showControlCenter());
        topBar.addView(status, new LayoutParams(-2, style.dp(44)));
        control = style.icon(R.drawable.ic_desktop_controls, "Control Center", 13);
        control.setOnClickListener(view -> showControlCenter());
        topBar.addView(control, new LayoutParams(style.dp(44), style.dp(44)));
        addView(topBar, new LayoutParams(-1, style.dp(46)));

        workspace = new Workspace();
        addView(workspace, new LayoutParams(-1, 0, 1));
        dockArea = new FrameLayout(activity);
        dock = new LinearLayout(activity);
        dock.setGravity(Gravity.CENTER);
        dock.setPadding(style.dp(5), style.dp(3), style.dp(5), style.dp(2));
        dockArea.addView(dock, new FrameLayout.LayoutParams(-2, -2, Gravity.CENTER));
        dockBorder = new View(activity);
        dockBorder.setBackgroundColor(BORDER);
        dockArea.addView(dockBorder, new FrameLayout.LayoutParams(-1, style.dp(1), Gravity.TOP));
        addView(dockArea, new LayoutParams(-1, -2));
        refreshDock();

        LaunchItem launchpad = new LaunchItem("Launchpad", R.drawable.ic_desktop_launcher,
                0xff2d2d2d, INACTIVE, this::showLauncher);
        dock.addView(dockItem(launchpad, null), new LayoutParams(style.dp(48), style.dp(49)));
        View divider = new View(activity);
        divider.setBackgroundColor(BORDER);
        LayoutParams dividerParams = new LayoutParams(style.dp(1), style.dp(23));
        dividerParams.setMargins(style.dp(3), 0, style.dp(3), 0);
        dock.addView(divider, dividerParams);

        addView(keyBar, new LayoutParams(-1, -2));
        keyBar.setVisibility(GONE);
    }

    void addWindow(Pane pane, View content, View... actions) {
        DesktopWindow window = new DesktopWindow(pane, content, actions);
        windows.put(pane, window);
        workspace.addView(window, new ViewGroup.LayoutParams(-1, -1));
        dock.addView(dockItem(item(pane), window), new LayoutParams(style.dp(48), style.dp(49)));
    }

    void restore(Bundle saved) {
        if (saved == null || !saved.containsKey("activePane")) {
            open(Pane.TERMINAL);
            return;
        }
        keysPinned = saved.getBoolean("keysPinned");
        int[] order = saved.getIntArray("windowOrder");
        if (order != null) {
            for (int index : order) {
                DesktopWindow window = windows.get(Pane.values()[index]);
                Bundle state = saved.getBundle("window" + index);
                if (window == null || state == null) continue;
                window.open = state.getBoolean("open");
                window.minimized = state.getBoolean("minimized");
                window.maximized = state.getBoolean("maximized");
                window.offsetX = style.dp(state.getFloat("x"));
                window.offsetY = style.dp(state.getFloat("y"));
                window.bringToFront();
            }
        }
        int focused = saved.getInt("activePane");
        focus(focused == -1 ? null : Pane.values()[focused]);
    }

    void save(Bundle out) {
        out.putInt("activePane", active == null ? -1 : active.ordinal());
        out.putBoolean("keysPinned", keysPinned);
        int[] order = new int[workspace.getChildCount()];
        for (int index = 0; index < order.length; index++) {
            DesktopWindow window = (DesktopWindow) workspace.getChildAt(index);
            int id = window.pane.ordinal();
            order[index] = id;
            Bundle state = new Bundle();
            state.putBoolean("open", window.open);
            state.putBoolean("minimized", window.minimized);
            state.putBoolean("maximized", window.maximized);
            float density = getResources().getDisplayMetrics().density;
            state.putFloat("x", window.offsetX / density);
            state.putFloat("y", window.offsetY / density);
            out.putBundle("window" + id, state);
        }
        out.putIntArray("windowOrder", order);
    }

    void open(Pane pane) {
        DesktopWindow window = windows.get(pane);
        window.open = true;
        window.minimized = false;
        focus(pane);
    }

    private void focus(Pane pane) {
        active = pane;
        if (pane != null) windows.get(pane).bringToFront();
        refreshWindows();
        focusChanged.accept(pane);
    }

    private void hide(DesktopWindow window, boolean close) {
        window.open = !close;
        window.minimized = !close;
        if (close) {
            window.maximized = false;
            window.offsetX = window.offsetY = 0;
        }
        if (active != window.pane) {
            refreshWindows();
            return;
        }
        Pane next = null;
        for (int index = workspace.getChildCount() - 1; index >= 0; index--) {
            DesktopWindow candidate = (DesktopWindow) workspace.getChildAt(index);
            if (candidate.open && !candidate.minimized) {
                next = candidate.pane;
                break;
            }
        }
        focus(next);
    }

    private void refreshWindows() {
        for (DesktopWindow window : windows.values()) {
            boolean selected = window.pane == active;
            boolean shown = window.open && !window.minimized && (!compact || selected);
            window.setVisibility(shown ? VISIBLE : GONE);
            window.titleBar.setBackgroundColor(selected ? TITLE : INACTIVE);
            window.setElevation(compact ? 0 : style.dp(selected ? 8 : 3));
            window.dockTile.setSelected(selected);
            window.runningDot.setVisibility(window.open ? VISIBLE : INVISIBLE);
            window.runningDot.setBackground(style.panel(selected ? TEXT : FAINT, 6, 0));
            window.maximize.setVisibility(compact ? GONE : VISIBLE);
            String action = window.maximized ? "Restore " : "Maximize ";
            describe(window.maximize, action + window.pane.label + " window");
            style.image(window.maximize, window.maximized
                    ? R.drawable.ic_desktop_restore : R.drawable.ic_desktop_maximize, MUTED);
        }
        workspace.requestLayout();
        refreshBars();
    }

    private void refreshDock() {
        dock.setLayoutParams(new FrameLayout.LayoutParams(compact ? -1 : -2, -2, Gravity.CENTER));
        dock.setBackground(compact ? style.panel(0xeb111111, 0, 0)
                : style.panel(0xe61a1a1a, 17, 0x35ffffff));
        dockArea.setPadding(0, compact ? 0 : style.dp(3), 0, compact ? 0 : style.dp(7));
        dockBorder.setVisibility(compact ? VISIBLE : GONE);
    }

    void updateGuest(String state, int color, String action, boolean enabled) {
        if (!state.equals(guestStatus) || color != guestColor) {
            guestStatus = state;
            guestColor = color;
            status.setText(state);
            statusDot.setBackground(style.panel(color, 8, 0));
            if (controlStatus != null) {
                controlStatus.setText(state);
                controlStatus.setTextColor(color);
            }
        }
        powerLabel = action;
        powerEnabled = enabled;
        if (controlPower != null) {
            if (!action.contentEquals(controlPower.getText())) controlPower.setText(action);
            controlPower.setEnabled(enabled);
        }
    }

    void setWallpaper(Wallpaper wallpaper) {
        GradientDrawable background = new GradientDrawable(GradientDrawable.Orientation.TL_BR,
                wallpaper.colors);
        if (wallpaper == Wallpaper.MIDNIGHT) {
            background.setGradientType(GradientDrawable.RADIAL_GRADIENT);
            background.setGradientCenter(.5f, .35f);
            background.setGradientRadius(style.dp(550));
        }
        setBackground(background);
    }

    boolean imeVisible() { return imeVisible; }

    void setImeVisible(boolean visible) {
        if (imeVisible == visible) return;
        imeVisible = visible;
        refreshBars();
    }

    boolean keysPinned() { return keysPinned; }

    void toggleKeys() {
        keysPinned = !keysPinned;
        refreshBars();
    }

    private void refreshBars() {
        boolean typing = imeVisible && active == Pane.TERMINAL;
        topBar.setVisibility(typing ? GONE : VISIBLE);
        dockArea.setVisibility(typing ? GONE : VISIBLE);
        keyBar.setVisibility(active == Pane.TERMINAL && (imeVisible || keysPinned) ? VISIBLE : GONE);
    }

    private LaunchItem item(Pane pane) {
        return new LaunchItem(pane.label, pane.glyph, pane.top, pane.bottom, () -> open(pane));
    }

    private FrameLayout dockItem(LaunchItem item, DesktopWindow window) {
        FrameLayout outer = new FrameLayout(activity);
        ImageView glyph = style.glyph(item.glyph(), TEXT);
        glyph.setPadding(style.dp(10), style.dp(10), style.dp(10), style.dp(10));
        glyph.setBackground(style.tile(item.top(), item.bottom(), 11));
        FrameLayout.LayoutParams face = new FrameLayout.LayoutParams(style.dp(39), style.dp(39),
                Gravity.TOP | Gravity.CENTER_HORIZONTAL);
        face.topMargin = style.dp(2);
        outer.addView(glyph, face);
        FrameLayout hit = new FrameLayout(activity);
        hit.setBackground(style.touch(0, 11, 0));
        hit.setFocusable(true);
        describe(hit, item.label());
        hit.setOnClickListener(view -> item.action().run());
        // The highlight sits behind the tile with room around its edge.
        outer.addView(hit, 0, new FrameLayout.LayoutParams(-1, style.dp(46)));
        if (window != null) {
            View dot = new View(activity);
            FrameLayout.LayoutParams dotParams = new FrameLayout.LayoutParams(style.dp(4),
                    style.dp(4), Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
            dotParams.bottomMargin = style.dp(1);
            outer.addView(dot, dotParams);
            window.runningDot = dot;
            window.dockTile = hit;
        }
        return outer;
    }

    private void showControlCenter() {
        if (controlCenter != null) return;
        LinearLayout panel = new LinearLayout(activity);
        panel.setOrientation(VERTICAL);
        panel.setPadding(style.dp(14), style.dp(12), style.dp(14), style.dp(12));
        panel.setBackground(style.panel(TITLE, 14, BORDER));

        panel.addView(style.title("Control Center", 16));
        LinearLayout stateRow = new LinearLayout(activity);
        stateRow.setGravity(Gravity.CENTER_VERTICAL);
        controlStatus = style.title(guestStatus, 13);
        controlStatus.setTextColor(guestColor);
        stateRow.addView(controlStatus, new LayoutParams(0, -2, 1));
        controlPower = style.button(powerLabel);
        controlPower.setEnabled(powerEnabled);
        controlPower.setOnClickListener(view -> {
            controlCenter.dismiss();
            power.run();
        });
        stateRow.addView(controlPower, new LayoutParams(-2, style.dp(44)));
        LayoutParams rowParams = new LayoutParams(-1, -2);
        rowParams.topMargin = style.dp(8);
        panel.addView(stateRow, rowParams);

        LinearLayout shortcuts = new LinearLayout(activity);
        for (Pane pane : new Pane[] {Pane.SETTINGS, Pane.SYSTEM}) {
            Button shortcut = style.button(pane.label);
            shortcut.setOnClickListener(view -> {
                controlCenter.dismiss();
                open(pane);
            });
            LayoutParams params = new LayoutParams(0, style.dp(44), 1);
            params.rightMargin = pane == Pane.SYSTEM ? 0 : style.dp(8);
            shortcuts.addView(shortcut, params);
        }
        LayoutParams shortcutsParams = new LayoutParams(-1, -2);
        shortcutsParams.topMargin = style.dp(10);
        panel.addView(shortcuts, shortcutsParams);

        int width = Math.min(style.dp(310), getWidth() - getPaddingLeft() - getPaddingRight() - style.dp(12));
        controlCenter = new PopupWindow(panel, width, -2, true);
        controlCenter.setBackgroundDrawable(style.panel(TITLE, 14, BORDER));
        controlCenter.setElevation(style.dp(16));
        controlCenter.setOutsideTouchable(true);
        controlCenter.setOnDismissListener(() -> {
            controlCenter = null;
            controlStatus = null;
            controlPower = null;
        });
        controlCenter.showAsDropDown(control, -style.dp(4), style.dp(4), Gravity.END);
    }

    void dismissOverlays() {
        if (launcher != null) launcher.dismiss();
        if (controlCenter != null) controlCenter.dismiss();
    }

    private void showLauncher() {
        if (launcher != null) return;
        Dialog dialog = new Dialog(activity);
        launcher = dialog;
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        dialog.setOnDismissListener(ignored -> launcher = null);
        LinearLayout panel = new LinearLayout(activity);
        panel.setOrientation(VERTICAL);
        panel.setFocusableInTouchMode(true);
        panel.setPadding(style.dp(14), style.dp(6), style.dp(14), style.dp(12));
        panel.setBackground(style.panel(INACTIVE, 16, BORDER));

        LinearLayout header = new LinearLayout(activity);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.addView(style.title("Launchpad", 16), new LayoutParams(0, -2, 1));
        ImageButton close = style.icon(R.drawable.ic_desktop_close, "Close Launchpad", 12);
        close.setOnClickListener(view -> dialog.dismiss());
        header.addView(close, new LayoutParams(style.dp(44), style.dp(44)));
        panel.addView(header);

        LinearLayout searchBar = new LinearLayout(activity);
        searchBar.setGravity(Gravity.CENTER_VERTICAL);
        searchBar.setPadding(style.dp(11), 0, style.dp(8), 0);
        searchBar.setBackground(style.panel(TITLE, 9, BORDER));
        searchBar.addView(style.glyph(R.drawable.ic_desktop_search, MUTED),
                new LayoutParams(style.dp(18), style.dp(18)));
        EditText search = new EditText(activity);
        search.setTextSize(14);
        search.setTypeface(style.regular);
        search.setTextColor(TEXT);
        search.setHintTextColor(MUTED);
        search.setHint("Search apps");
        search.setSingleLine();
        search.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        search.setImeOptions(EditorInfo.IME_ACTION_GO | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        search.setBackground(null);
        search.setPadding(style.dp(9), 0, 0, 0);
        searchBar.addView(search, new LayoutParams(0, -1, 1));
        panel.addView(searchBar, new LayoutParams(-1, style.dp(44)));

        ScrollView scroll = new ScrollView(activity);
        scroll.setVerticalScrollBarEnabled(false);
        LinearLayout grid = new LinearLayout(activity);
        grid.setOrientation(VERTICAL);
        scroll.addView(grid);
        LayoutParams gridParams = new LayoutParams(-1, -2);
        gridParams.topMargin = style.dp(10);
        panel.addView(scroll, gridParams);

        List<LaunchItem> apps = Arrays.asList(item(Pane.TERMINAL), item(Pane.DISPLAY), item(Pane.SETTINGS),
                item(Pane.SYSTEM), new LaunchItem("Shared files", R.drawable.ic_desktop_files,
                        0xff225479, 0xff172433, openFiles));
        Runnable refresh = () -> {
            String query = search.getText().toString().trim().toLowerCase(Locale.ROOT);
            List<LaunchItem> matches = new ArrayList<>();
            for (LaunchItem app : apps) {
                if (app.label().toLowerCase(Locale.ROOT).contains(query)) matches.add(app);
            }
            grid.removeAllViews();
            if (matches.isEmpty()) {
                TextView empty = style.label("No apps found", 13, MUTED);
                empty.setGravity(Gravity.CENTER);
                grid.addView(empty, new LayoutParams(-1, style.dp(84)));
                return;
            }
            for (int index = 0; index < matches.size(); index += 3) {
                LinearLayout row = new LinearLayout(activity);
                for (int column = 0; column < 3; column++) {
                    int position = index + column;
                    View tile = position < matches.size() ? launcherTile(matches.get(position), dialog)
                            : new View(activity);
                    row.addView(tile, new LayoutParams(0, style.dp(83), 1));
                }
                grid.addView(row, new LayoutParams(-1, -2));
            }
        };
        search.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {
                refresh.run();
            }
            @Override public void afterTextChanged(Editable text) {}
        });
        search.setOnEditorActionListener((view, action, event) -> {
            if (action != EditorInfo.IME_ACTION_GO || grid.getChildCount() == 0 ||
                    !(grid.getChildAt(0) instanceof LinearLayout row)) return false;
            return row.getChildAt(0).performClick();
        });
        refresh.run();

        dialog.setContentView(panel);
        var window = dialog.getWindow();
        window.setBackgroundDrawableResource(android.R.color.transparent);
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN
                | WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        panel.requestFocus();
        dialog.show();
        int width = Math.min(style.dp(490), getWidth() - getPaddingLeft() - getPaddingRight() - style.dp(26));
        window.setLayout(width, -2);
    }

    private View launcherTile(LaunchItem item, Dialog dialog) {
        LinearLayout tile = new LinearLayout(activity);
        tile.setOrientation(VERTICAL);
        tile.setGravity(Gravity.CENTER);
        tile.setBackground(style.touch(0, 11, 0));
        tile.setFocusable(true);
        describe(tile, item.label());
        ImageView icon = style.glyph(item.glyph(), TEXT);
        icon.setPadding(style.dp(12), style.dp(12), style.dp(12), style.dp(12));
        icon.setBackground(style.tile(item.top(), item.bottom(), 12));
        tile.addView(icon, new LayoutParams(style.dp(48), style.dp(48)));
        TextView label = style.title(item.label(), 12);
        label.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        LayoutParams labelParams = new LayoutParams(-2, -2);
        labelParams.topMargin = style.dp(6);
        tile.addView(label, labelParams);
        tile.setOnClickListener(view -> {
            dialog.dismiss();
            item.action().run();
        });
        return tile;
    }

    private final class Workspace extends ViewGroup {
        private final ImageView mark = style.glyph(R.drawable.ic_unkernel, 0);

        Workspace() {
            super(activity);
            setWillNotDraw(false);
            mark.getDrawable().setAlpha(52);
        }

        @Override protected void onDraw(Canvas canvas) {
            var logo = mark.getDrawable();
            int size = style.dp(91);
            int left = (getWidth() - size) / 2;
            int top = (getHeight() - size) / 2;
            logo.setBounds(left, top, left + size, top + size);
            logo.draw(canvas);
        }

        @Override protected void onMeasure(int widthSpec, int heightSpec) {
            int width = MeasureSpec.getSize(widthSpec);
            int height = MeasureSpec.getSize(heightSpec);
            setMeasuredDimension(width, height);
            boolean small = width < style.dp(640);
            if (small != compact) {
                compact = small;
                post(() -> {
                    refreshDock();
                    refreshWindows();
                });
            }
            for (int index = 0; index < getChildCount(); index++) {
                DesktopWindow window = (DesktopWindow) getChildAt(index);
                if (window.getVisibility() == GONE) continue;
                boolean full = compact || window.maximized || imeVisible;
                int maxWidth = Math.max(0, width - style.dp(full ? 10 : 28));
                int maxHeight = Math.max(0, height - style.dp(full ? 6 : 22));
                int windowWidth = full ? maxWidth : Math.min(maxWidth, style.dp(window.pane.width));
                int windowHeight = full ? maxHeight : Math.min(maxHeight, style.dp(window.pane.height));
                window.measure(MeasureSpec.makeMeasureSpec(windowWidth, MeasureSpec.EXACTLY),
                        MeasureSpec.makeMeasureSpec(windowHeight, MeasureSpec.EXACTLY));
            }
        }

        @Override protected void onLayout(boolean changed, int l, int t, int r, int b) {
            for (int index = 0; index < getChildCount(); index++) {
                DesktopWindow window = (DesktopWindow) getChildAt(index);
                if (window.getVisibility() == GONE) continue;
                int width = window.getMeasuredWidth();
                int height = window.getMeasuredHeight();
                int gapX = getWidth() - width;
                int gapY = getHeight() - height;
                int left = gapX / 2;
                int top = gapY / 2;
                if (!compact && !window.maximized && !imeVisible) {
                    int offset = window.pane.ordinal() * 21 - 25;
                    left = Math.max(0, Math.min(gapX, left + style.dp(offset) + window.offsetX));
                    top = Math.max(0, Math.min(gapY, top + style.dp(offset) + window.offsetY));
                }
                window.layout(left, top, left + width, top + height);
            }
        }
    }

    private final class DesktopWindow extends LinearLayout {
        final Pane pane;
        final LinearLayout titleBar;
        final ImageButton maximize;
        View dockTile;
        View runningDot;
        boolean open;
        boolean minimized;
        boolean maximized;
        int offsetX;
        int offsetY;
        private float dragX;
        private float dragY;
        private int startLeft;
        private int startTop;

        @SuppressLint("ClickableViewAccessibility") // The title drags the window. Buttons handle its actions.
        DesktopWindow(Pane pane, View content, View[] actions) {
            super(activity);
            this.pane = pane;
            setOrientation(VERTICAL);
            setBackground(style.panel(SURFACE, 11, BORDER));
            setClipToOutline(true);
            setPadding(style.dp(1), style.dp(1), style.dp(1), style.dp(1));

            titleBar = new LinearLayout(activity);
            titleBar.setGravity(Gravity.CENTER_VERTICAL);
            titleBar.setPadding(style.dp(9), 0, style.dp(2), 0);
            titleBar.addView(style.glyph(pane.glyph, MUTED), new LayoutParams(style.dp(17), style.dp(17)));
            TextView title = style.title(pane.label, 13);
            title.setGravity(Gravity.CENTER_VERTICAL);
            LayoutParams titleParams = new LayoutParams(0, -1, 1);
            titleParams.leftMargin = style.dp(7);
            titleBar.addView(title, titleParams);
            title.setOnTouchListener(this::dragTitle);
            for (View action : actions) titleBar.addView(action, windowButtonParams());
            ImageButton minimize = style.icon(R.drawable.ic_desktop_minimize,
                    "Minimize " + pane.label + " window", 13);
            minimize.setOnClickListener(view -> hide(this, false));
            titleBar.addView(minimize, windowButtonParams());
            maximize = style.icon(R.drawable.ic_desktop_maximize, "Maximize " + pane.label + " window", 13);
            maximize.setOnClickListener(view -> {
                maximized = !maximized;
                refreshWindows();
            });
            titleBar.addView(maximize, windowButtonParams());
            ImageButton close = style.icon(R.drawable.ic_desktop_close, "Close " + pane.label + " window", 13);
            close.setOnClickListener(view -> hide(this, true));
            titleBar.addView(close, windowButtonParams());
            addView(titleBar, new LayoutParams(-1, style.dp(44)));
            View separator = new View(activity);
            separator.setBackgroundColor(LINE);
            addView(separator, new LayoutParams(-1, style.dp(1)));
            addView(content, new LayoutParams(-1, 0, 1));
            setVisibility(GONE);
        }

        private LayoutParams windowButtonParams() {
            return new LayoutParams(style.dp(44), style.dp(42));
        }

        @Override public boolean onInterceptTouchEvent(MotionEvent event) {
            if (event.getActionMasked() == MotionEvent.ACTION_DOWN && active != pane) focus(pane);
            return super.onInterceptTouchEvent(event);
        }

        private boolean dragTitle(View view, MotionEvent event) {
            if (compact || maximized || imeVisible) return false;
            if (event.getActionMasked() == MotionEvent.ACTION_DOWN) {
                dragX = event.getRawX();
                dragY = event.getRawY();
                startLeft = getLeft();
                startTop = getTop();
                return true;
            }
            if (event.getActionMasked() == MotionEvent.ACTION_MOVE) {
                int gapX = workspace.getWidth() - getWidth();
                int gapY = workspace.getHeight() - getHeight();
                int targetX = Math.max(0, Math.min(gapX, startLeft + Math.round(event.getRawX() - dragX)));
                int targetY = Math.max(0, Math.min(gapY, startTop + Math.round(event.getRawY() - dragY)));
                int offset = style.dp(pane.ordinal() * 21 - 25);
                offsetX = targetX - gapX / 2 - offset;
                offsetY = targetY - gapY / 2 - offset;
                workspace.requestLayout();
            }
            if (event.getActionMasked() == MotionEvent.ACTION_UP) view.performClick();
            return true;
        }
    }
}
