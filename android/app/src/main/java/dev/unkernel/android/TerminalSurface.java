// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Typeface;
import android.text.InputType;
import android.util.TypedValue;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

import com.termux.terminal.KeyHandler;
import com.termux.terminal.TerminalEmulator;
import com.termux.terminal.TextStyle;
import com.termux.view.TerminalRenderer;

final class TerminalSurface extends View {
    private final VmSession session;
    private final TerminalRenderer renderer;
    private final Runnable controlChanged;
    private TerminalEmulator lastTerminal;
    private boolean control;
    private int topRow;
    private float touchStart;
    private int touchRow;
    private boolean scrolling;

    TerminalSurface(Context context, VmSession session, Typeface font, Runnable controlChanged) {
        super(context);
        this.session = session;
        this.controlChanged = controlChanged;
        int textSize = Math.round(TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, 13,
                getResources().getDisplayMetrics()));
        renderer = new TerminalRenderer(textSize, font);
        setFocusableInTouchMode(true);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_YES);
        setContentDescription("Linux terminal");
    }

    @Override protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
        if (width <= getPaddingLeft() + getPaddingRight() ||
                height <= getPaddingTop() + getPaddingBottom()) return;
        int line = renderer.getFontLineSpacing();
        float cell = renderer.getFontWidth();
        int columns = Math.max(4, (int) ((width - getPaddingLeft() - getPaddingRight()) / cell));
        int rows = Math.max(4, (height - getPaddingTop() - getPaddingBottom()) / line);
        session.resize(columns, rows, Math.round(cell), line);
        topRow = 0;
    }

    @Override protected void onDraw(Canvas canvas) {
        TerminalEmulator terminal = session.terminal();
        canvas.drawColor(terminal.mColors.mCurrentColors[TextStyle.COLOR_INDEX_BACKGROUND]);
        int state = canvas.save();
        canvas.translate(getPaddingLeft(), getPaddingTop());
        renderer.render(terminal, canvas, topRow, -10000, -10000, -1, -1);
        canvas.restoreToCount(state);
    }

    void update() {
        TerminalEmulator terminal = session.terminal();
        if (lastTerminal != terminal) {
            lastTerminal = terminal;
            topRow = 0;
        } else if (topRow < 0) {
            topRow = Math.max(-terminal.getScreen().getActiveTranscriptRows(),
                    topRow - terminal.getScrollCounter());
        }
        terminal.clearScrollCounter();
        invalidate();
    }

    String screenText() {
        TerminalEmulator terminal = session.terminal();
        return terminal.getSelectedText(0, topRow, terminal.mColumns - 1, topRow + terminal.mRows - 1);
    }

    @Override public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo node) {
        super.onInitializeAccessibilityNodeInfo(node);
        node.setClassName("android.widget.TextView");
        node.setText(screenText());
    }

    void toggleControl() {
        control = !control;
        controlChanged.run();
    }

    boolean control() { return control; }

    void sendKey(int key) {
        handleKey(key, control ? KeyHandler.KEYMOD_CTRL : 0);
        clearControl();
    }

    void type(String text, boolean forceControl) {
        sendText(text, forceControl || control, false);
    }

    private void clearControl() {
        if (control) toggleControl();
    }

    private boolean handleKey(int key, int modifiers) {
        TerminalEmulator terminal = session.terminal();
        String sequence = KeyHandler.getCode(key, modifiers, terminal.isCursorKeysApplicationMode(),
                terminal.isKeypadApplicationMode());
        if (sequence == null) return false;
        send(sequence);
        return true;
    }

    private void send(String text) {
        topRow = 0;
        invalidate();
        session.send(text);
    }

    private void sendText(String text, boolean ctrl, boolean alt) {
        if (!text.isEmpty() && ctrl) {
            char first = text.charAt(0);
            int upper = Character.toUpperCase(first);
            if (upper >= '@' && upper <= '_') {
                text = String.valueOf((char) (upper & 31)) + text.substring(1);
            } else if (first == ' ') {
                text = "\0" + text.substring(1);
            } else if (first == '?') {
                text = "\u007f" + text.substring(1);
            }
        }
        send((alt ? "\u001b" : "") + text.replace("\n", "\r"));
        clearControl();
    }

    @Override public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (keyCode == KeyEvent.KEYCODE_BACK || KeyEvent.isModifierKey(keyCode)) {
            return super.onKeyDown(keyCode, event);
        }
        boolean ctrl = control || event.isCtrlPressed();
        int mods = (ctrl ? KeyHandler.KEYMOD_CTRL : 0)
                | (event.isAltPressed() ? KeyHandler.KEYMOD_ALT : 0)
                | (event.isShiftPressed() ? KeyHandler.KEYMOD_SHIFT : 0)
                | (event.isNumLockOn() ? KeyHandler.KEYMOD_NUM_LOCK : 0);
        if (handleKey(keyCode, mods)) {
            clearControl();
            return true;
        }
        int codePoint = event.getUnicodeChar(event.getMetaState() &
                ~(KeyEvent.META_CTRL_MASK | KeyEvent.META_ALT_MASK));
        if (codePoint != 0 && Character.isValidCodePoint(codePoint)) {
            sendText(new String(Character.toChars(codePoint)), ctrl, event.isAltPressed());
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    void showKeyboard() {
        requestFocus();
        getContext().getSystemService(InputMethodManager.class)
                .showSoftInput(this, InputMethodManager.SHOW_IMPLICIT);
    }

    @Override public boolean performClick() {
        super.performClick();
        showKeyboard();
        return true;
    }

    @Override public boolean onTouchEvent(MotionEvent event) {
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                touchStart = event.getY();
                touchRow = topRow;
                scrolling = false;
                return true;
            case MotionEvent.ACTION_MOVE:
                float delta = event.getY() - touchStart;
                scrolling |= Math.abs(delta) > ViewConfiguration.get(getContext()).getScaledTouchSlop();
                if (scrolling) {
                    int oldest = -session.terminal().getScreen().getActiveTranscriptRows();
                    topRow = Math.max(oldest, Math.min(0,
                            touchRow - Math.round(delta / renderer.getFontLineSpacing())));
                    invalidate();
                }
                return true;
            case MotionEvent.ACTION_UP:
                if (!scrolling) performClick();
                return true;
            case MotionEvent.ACTION_CANCEL:
                return true;
            default:
                return super.onTouchEvent(event);
        }
    }

    @Override public boolean onCheckIsTextEditor() { return true; }

    @Override public InputConnection onCreateInputConnection(EditorInfo info) {
        info.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD;
        info.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
                | EditorInfo.IME_ACTION_NONE;
        return new BaseInputConnection(this, true) {
            private String composition = "";

            @Override public boolean setComposingText(CharSequence text, int cursor) {
                composition = text.toString();
                return true;
            }

            @Override public boolean finishComposingText() {
                if (!composition.isEmpty()) commitText(composition, 1);
                return true;
            }

            @Override public boolean commitText(CharSequence text, int cursor) {
                composition = "";
                sendText(text.toString(), control, false);
                return true;
            }

            @Override public boolean deleteSurroundingText(int before, int after) {
                if (!composition.isEmpty()) {
                    int end = Math.max(0, composition.length() - before);
                    composition = composition.substring(0, end);
                    return true;
                }
                StringBuilder keys = new StringBuilder();
                for (int i = 0; i < Math.min(before, 1024); i++) keys.append('\u007f');
                for (int i = 0; i < Math.min(after, 1024); i++) keys.append("\u001b[3~");
                send(keys.toString());
                return true;
            }

            @Override public boolean deleteSurroundingTextInCodePoints(int before, int after) {
                return deleteSurroundingText(before, after);
            }

            @Override public boolean performEditorAction(int action) {
                send("\r");
                return true;
            }
        };
    }
}
