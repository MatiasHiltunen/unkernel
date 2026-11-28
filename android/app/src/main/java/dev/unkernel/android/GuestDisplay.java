// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Rect;
import android.graphics.RectF;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;

import java.util.HashSet;
import java.util.Set;

final class GuestDisplay extends View {
    private static final int[] LETTERS = {
        30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50,
        49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44
    };
    private final VmSession session;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
    private final RectF picture = new RectF();
    private final Set<Integer> pressed = new HashSet<>();
    private final Runnable tick = this::readFrame;
    private Bitmap bitmap;
    private int[] pixels;
    private boolean pointerDown;
    private int lastX;
    private int lastY;

    GuestDisplay(Context context, VmSession session) {
        super(context);
        this.session = session;
        setFocusableInTouchMode(true);
        setContentDescription("Linux display");
        paint.setTextAlign(Paint.Align.CENTER);
        paint.setTextSize(14 * getResources().getDisplayMetrics().scaledDensity);
        paint.setColor(Color.LTGRAY);
    }

    void sessionChanged() {
        if (session == null) return;
        removeCallbacks(tick);
        if (isShown() && getWindowVisibility() == VISIBLE && session.active()) post(tick);
        if (!session.active()) clearPicture();
    }

    @Override protected void onWindowVisibilityChanged(int visibility) {
        super.onWindowVisibilityChanged(visibility);
        sessionChanged();
    }

    @Override protected void onVisibilityChanged(View changed, int visibility) {
        super.onVisibilityChanged(changed, visibility);
        sessionChanged();
    }

    @Override protected void onDetachedFromWindow() {
        removeCallbacks(tick);
        releaseInput();
        super.onDetachedFromWindow();
    }

    private void readFrame() {
        if (!isShown() || getWindowVisibility() != VISIBLE || !session.active()) return;
        if (pixels == null) pixels = new int[1024 * 1024];
        long shape = session.frame(pixels);
        if (shape < 0) {
            clearPicture();
        } else if (shape > 0) {
            int width = (int) (shape >>> 32);
            int height = (int) shape;
            if (bitmap == null || bitmap.getWidth() != width || bitmap.getHeight() != height) {
                bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
                sizePicture();
            }
            bitmap.setPixels(pixels, 0, width, 0, 0, width, height);
            invalidate();
        }
        postDelayed(tick, 33);
    }

    private void clearPicture() {
        if (bitmap == null) return;
        bitmap = null;
        picture.setEmpty();
        invalidate();
    }

    @Override protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
        sizePicture();
    }

    private void sizePicture() {
        if (bitmap == null) return;
        float scale = Math.min((float) getWidth() / bitmap.getWidth(), (float) getHeight() / bitmap.getHeight());
        float width = bitmap.getWidth() * scale;
        float height = bitmap.getHeight() * scale;
        float left = (getWidth() - width) / 2, top = (getHeight() - height) / 2;
        picture.set(left, top, left + width, top + height);
    }

    @Override protected void onDraw(Canvas canvas) {
        canvas.drawColor(Color.BLACK);
        if (bitmap == null) {
            canvas.drawText("Waiting for a guest framebuffer", getWidth() / 2f, getHeight() / 2f, paint);
        } else {
            canvas.drawBitmap(bitmap, null, picture, paint);
        }
    }

    @Override public boolean onTouchEvent(MotionEvent event) {
        if (picture.isEmpty()) return super.onTouchEvent(event);
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN -> {
                if (!picture.contains(event.getX(), event.getY())) return false;
                requestFocus();
                pointerDown = true;
                point(event, 1);
            }
            case MotionEvent.ACTION_MOVE -> { if (pointerDown) point(event, -1); }
            case MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                if (pointerDown) point(event, 0);
                pointerDown = false;
                if (event.getActionMasked() == MotionEvent.ACTION_UP) performClick();
            }
            default -> {}
        }
        return true;
    }

    @Override public boolean performClick() {
        super.performClick();
        return true;
    }

    @Override public boolean onGenericMotionEvent(MotionEvent event) {
        if (!picture.isEmpty() && event.getActionMasked() == MotionEvent.ACTION_HOVER_MOVE) {
            point(event, -1);
            return true;
        }
        return super.onGenericMotionEvent(event);
    }

    private void point(MotionEvent event, int button) {
        lastX = Math.round(32767 * (event.getX() - picture.left) / picture.width());
        lastY = Math.round(32767 * (event.getY() - picture.top) / picture.height());
        session.pointer(lastX, lastY, button);
    }

    @Override public boolean onKeyDown(int key, KeyEvent event) {
        if (key == KeyEvent.KEYCODE_BACK) return super.onKeyDown(key, event);
        int code = linuxKey(event);
        if (code == 0) return super.onKeyDown(key, event);
        if (pressed.add(code)) session.key(code, true);
        return true;
    }

    @Override public boolean onKeyUp(int key, KeyEvent event) {
        int code = linuxKey(event);
        if (!pressed.remove(code)) return super.onKeyUp(key, event);
        session.key(code, false);
        return true;
    }

    @Override protected void onFocusChanged(boolean focused, int direction, Rect previous) {
        super.onFocusChanged(focused, direction, previous);
        if (!focused && pressed != null) releaseInput();
    }

    private void releaseInput() {
        if (pointerDown) session.pointer(lastX, lastY, 0);
        pointerDown = false;
        for (int key : pressed) session.key(key, false);
        pressed.clear();
    }

    private static int linuxKey(KeyEvent event) {
        int scan = event.getScanCode();
        if (scan >= 1 && scan <= 255) return scan;
        int key = event.getKeyCode();
        if (key >= KeyEvent.KEYCODE_A && key <= KeyEvent.KEYCODE_Z) return LETTERS[key - KeyEvent.KEYCODE_A];
        if (key >= KeyEvent.KEYCODE_1 && key <= KeyEvent.KEYCODE_9) return key - KeyEvent.KEYCODE_1 + 2;
        return switch (key) {
            case KeyEvent.KEYCODE_0 -> 11;
            case KeyEvent.KEYCODE_ESCAPE -> 1;
            case KeyEvent.KEYCODE_DEL -> 14;
            case KeyEvent.KEYCODE_TAB -> 15;
            case KeyEvent.KEYCODE_ENTER -> 28;
            case KeyEvent.KEYCODE_SHIFT_LEFT -> 42;
            case KeyEvent.KEYCODE_SHIFT_RIGHT -> 54;
            case KeyEvent.KEYCODE_ALT_LEFT -> 56;
            case KeyEvent.KEYCODE_SPACE -> 57;
            case KeyEvent.KEYCODE_CTRL_LEFT -> 29;
            case KeyEvent.KEYCODE_CTRL_RIGHT -> 97;
            case KeyEvent.KEYCODE_ALT_RIGHT -> 100;
            case KeyEvent.KEYCODE_DPAD_UP -> 103;
            case KeyEvent.KEYCODE_DPAD_LEFT -> 105;
            case KeyEvent.KEYCODE_DPAD_RIGHT -> 106;
            case KeyEvent.KEYCODE_DPAD_DOWN -> 108;
            default -> 0;
        };
    }
}
