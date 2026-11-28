// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.graphics.drawable.StateListDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.TextView;

final class DesktopStyle {
    static final int BLACK = 0xff000000;
    static final int SURFACE = 0xff0a0a0a;
    static final int TITLE = 0xff161616;
    static final int INACTIVE = 0xff111111;
    static final int HOVER = 0xff1a1a1a;
    static final int LINE = 0xff242424;
    static final int BORDER = 0xff333333;
    static final int TEXT = 0xffededed;
    static final int MUTED = 0xffa1a1a1;
    static final int FAINT = 0xff7d7d7d;
    static final int GREEN = 0xff45d483;
    static final int AMBER = 0xfff5a524;

    private final Context context;
    private final float density;
    final Typeface regular;
    private final Typeface medium;
    final Typeface mono;

    DesktopStyle(Context context) {
        this.context = context;
        density = context.getResources().getDisplayMetrics().density;
        regular = new Typeface.Builder(context.getAssets(), "fonts/Geist-Variable.ttf")
                .setFallback("sans-serif").build();
        medium = new Typeface.Builder(context.getAssets(), "fonts/Geist-Variable.ttf")
                .setFontVariationSettings("'wght' 500").setFallback("sans-serif-medium").build();
        mono = new Typeface.Builder(context.getAssets(), "fonts/GeistMono-Variable.ttf")
                .setFallback("monospace").build();
    }

    int dp(float size) {
        return Math.round(size * density);
    }

    GradientDrawable panel(int color, float radius, int stroke) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        shape.setCornerRadius(dp(radius));
        if (stroke != 0) shape.setStroke(dp(1), stroke);
        return shape;
    }

    RippleDrawable touch(int color, int radius, int stroke) {
        StateListDrawable states = new StateListDrawable();
        states.addState(new int[] {android.R.attr.state_selected}, panel(HOVER, radius, BORDER));
        states.addState(new int[] {android.R.attr.state_focused}, panel(HOVER, radius, BORDER));
        states.addState(new int[] {}, panel(color, radius, stroke));
        return new RippleDrawable(ColorStateList.valueOf(0x30ffffff), states, panel(TEXT, radius, 0));
    }

    GradientDrawable tile(int start, int end, int radius) {
        GradientDrawable shape = new GradientDrawable(GradientDrawable.Orientation.TL_BR,
                new int[] {start, end});
        shape.setCornerRadius(dp(radius));
        shape.setStroke(dp(1), 0x30ffffff);
        return shape;
    }

    TextView label(CharSequence text, int sp, int color) {
        TextView view = new TextView(context);
        view.setText(text);
        view.setTextSize(sp);
        view.setTypeface(regular);
        view.setTextColor(color);
        view.setIncludeFontPadding(false);
        return view;
    }

    TextView title(CharSequence text, int sp) {
        TextView view = label(text, sp, TEXT);
        view.setTypeface(medium);
        view.setSingleLine();
        view.setEllipsize(TextUtils.TruncateAt.END);
        return view;
    }

    ImageView glyph(int resource, int tint) {
        ImageView view = new ImageView(context);
        image(view, resource, tint);
        view.setScaleType(ImageView.ScaleType.FIT_CENTER);
        view.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        return view;
    }

    void image(ImageView view, int resource, int tint) {
        view.setImageResource(resource);
        view.setImageTintList(tint == 0 ? null : ColorStateList.valueOf(tint));
    }

    ImageButton icon(int resource, String name, int size) {
        ImageButton button = new ImageButton(context);
        image(button, resource, MUTED);
        button.setPadding(dp(size), dp(size), dp(size), dp(size));
        button.setScaleType(ImageView.ScaleType.FIT_CENTER);
        describe(button, name);
        button.setBackground(touch(0, 7, 0));
        return button;
    }

    Button button(String label) {
        Button button = new Button(context);
        button.setText(label);
        button.setTextSize(13);
        button.setTypeface(medium);
        button.setTextColor(new ColorStateList(
                new int[][] {new int[] {-android.R.attr.state_enabled}, new int[] {}},
                new int[] {FAINT, TEXT}));
        button.setAllCaps(false);
        button.setMinWidth(0);
        button.setMinHeight(0);
        button.setMinimumWidth(0);
        button.setMinimumHeight(0);
        button.setPadding(dp(10), 0, dp(10), 0);
        button.setGravity(Gravity.CENTER);
        button.setBackground(touch(TITLE, 8, LINE));
        button.setStateListAnimator(null);
        return button;
    }

    static void describe(View view, String name) {
        view.setContentDescription(name);
        view.setTooltipText(name);
    }
}
