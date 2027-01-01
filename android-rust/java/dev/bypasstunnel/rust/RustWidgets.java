package dev.bypasstunnel.rust;

import android.app.Activity;
import android.app.Dialog;
import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.VpnService;
import android.os.Build;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.RemoteViews;
import android.widget.SeekBar;
import android.widget.Switch;
import android.widget.TextView;
import android.widget.Toast;
import dev.bypasstunnel.app.rust.R;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONObject;

public final class RustWidgets {
    public static final String ACTION_TOGGLE = "dev.bypasstunnel.app.rust.WIDGET_TOGGLE";
    private static final String PREFS = "rust_widget_style";
    private static final float ICON_ROW_BIAS = 0.14f;

    public static final class WidgetStyle {
        public int bgOpacity;      // 0..100
        public int cornerDp;       // 8..32
        public boolean showBorder;
        public boolean showStatusDot;
        public boolean lightTheme;

        public WidgetStyle(int bgOpacity, int cornerDp, boolean showBorder, boolean showStatusDot, boolean lightTheme) {
            this.bgOpacity = clamp(bgOpacity, 0, 100);
            this.cornerDp = clamp(cornerDp, 8, 32);
            this.showBorder = showBorder;
            this.showStatusDot = showStatusDot;
            this.lightTheme = lightTheme;
        }
    }

    private enum StateKind { IDLE, CONNECTING, CONNECTED, ERROR }

    private RustWidgets() {}

    private static int clamp(int v, int lo, int hi) {
        return Math.max(lo, Math.min(hi, v));
    }

    private static float clampF(float v, float lo, float hi) {
        return Math.max(lo, Math.min(hi, v));
    }

    public static WidgetStyle loadStyle(Context ctx) {
        SharedPreferences sp = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        return new WidgetStyle(
            sp.getInt("widget_bg_opacity", 80),
            sp.getInt("widget_corner_dp", 20),
            sp.getBoolean("widget_show_border", true),
            sp.getBoolean("widget_show_dot", false),
            sp.getBoolean("widget_light_theme", false)
        );
    }

    public static void saveStyle(Context ctx, WidgetStyle s) {
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putInt("widget_bg_opacity", clamp(s.bgOpacity, 0, 100))
            .putInt("widget_corner_dp", clamp(s.cornerDp, 8, 32))
            .putBoolean("widget_show_border", s.showBorder)
            .putBoolean("widget_show_dot", s.showStatusDot)
            .putBoolean("widget_light_theme", s.lightTheme)
            .apply();
        updateAll(ctx);
    }

    private static StateKind stateKindOf(JSONObject st) {
        if (st.optBoolean("connecting", false)) return StateKind.CONNECTING;
        if (st.optBoolean("running", false)) return StateKind.CONNECTED;
        if (!st.optString("error", "").isEmpty()) return StateKind.ERROR;
        return StateKind.IDLE;
    }

    public static Bitmap renderCardBitmap(int widthPx, int heightPx, float density, WidgetStyle style) {
        float safeD = Math.max(density, 1f);
        return renderBoundedCardBitmap(
            widthPx / safeD,
            heightPx / safeD,
            widthPx / safeD,
            heightPx / safeD,
            density,
            style,
            0.5f,
            null,
            null
        );
    }

    private static Bitmap renderBoundedCardBitmap(
        float cellWDp,
        float cellHDp,
        float cardWDp,
        float cardHDp,
        float density,
        WidgetStyle style,
        float verticalBias,
        Boolean dotOn,
        StateKind powerState
    ) {
        float safeD = Math.max(density, 1f);
        float rawW = Math.max(cellWDp * safeD, 16f);
        float rawH = Math.max(cellHDp * safeD, 16f);
        float scale = Math.min(960f / Math.max(rawW, rawH), 1f);
        int w = Math.max((int) (rawW * scale), 16);
        int h = Math.max((int) (rawH * scale), 16);
        float effD = safeD * scale;

        float cw = clampF(cardWDp * effD, 16f, (float) w);
        float ch = clampF(cardHDp * effD, 16f, (float) h);
        float left = (w - cw) / 2f;
        float top = (h - ch) * clampF(verticalBias, 0f, 1f);

        Bitmap bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(bmp);
        float strokePx = style.showBorder ? 1.2f * effD : 0f;
        float inset = strokePx / 2f;
        RectF rect = new RectF(left + inset, top + inset, left + cw - inset, top + ch - inset);
        float r = Math.min(style.cornerDp * effD, Math.min(cw, ch) / 2f);

        int alpha = (int) ((clamp(style.bgOpacity, 0, 100) / 100f) * 255f);
        int baseRgb = style.lightTheme ? Color.rgb(0xE2, 0xE2, 0xE2) : Color.rgb(0x16, 0x16, 0x16);
        Paint fillPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        fillPaint.setColor(Color.argb(alpha, Color.red(baseRgb), Color.green(baseRgb), Color.blue(baseRgb)));
        canvas.drawRoundRect(rect, r, r, fillPaint);

        if (style.showBorder) {
            Paint borderPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
            borderPaint.setStyle(Paint.Style.STROKE);
            borderPaint.setStrokeWidth(strokePx);
            borderPaint.setColor(style.lightTheme ? 0x33121212 : 0x30FFFFFF);
            canvas.drawRoundRect(rect, r, r, borderPaint);
        }

        if (powerState != null) {
            drawPowerButton(canvas, left + cw / 2f, top + ch / 2f, Math.min(cw, ch), effD, style, powerState);
        }

        if (dotOn != null) {
            float dotR = 3.5f * effD;
            float dotInset = Math.min(10f * effD, Math.min(cw, ch) / 3f);
            Paint dotPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
            if (dotOn) {
                dotPaint.setColor(style.lightTheme ? 0xFF121212 : 0xFFE2E2E2);
            } else {
                dotPaint.setColor(0xFF4A5754);
            }
            canvas.drawCircle(left + cw - dotInset, top + dotInset, dotR, dotPaint);
        }
        return bmp;
    }

    private static void drawPowerButton(
        Canvas canvas,
        float cx,
        float cy,
        float side,
        float effD,
        WidgetStyle style,
        StateKind state
    ) {
        boolean light = style.lightTheme;
        float discR = side * 0.30f;
        Paint discFill = new Paint(Paint.ANTI_ALIAS_FLAG);
        Paint ringPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        ringPaint.setStyle(Paint.Style.STROKE);
        ringPaint.setStrokeWidth(1.4f * effD);
        int glyphColor;

        switch (state) {
            case CONNECTED:
                discFill.setColor(light ? 0xFF121212 : 0xFFE8E8E8);
                canvas.drawCircle(cx, cy, discR, discFill);
                ringPaint.setColor(light ? 0x2A121212 : 0x42FFFFFF);
                canvas.drawCircle(cx, cy, discR + 2.8f * effD, ringPaint);
                glyphColor = light ? 0xFFF2F2F2 : 0xFF121212;
                break;
            case CONNECTING:
                discFill.setColor(light ? 0x1F121212 : 0x2EFFFFFF);
                canvas.drawCircle(cx, cy, discR, discFill);
                ringPaint.setStrokeWidth(2.2f * effD);
                ringPaint.setColor(light ? 0xFF121212 : 0xFFE8E8E8);
                canvas.drawCircle(cx, cy, discR, ringPaint);
                glyphColor = light ? 0xFF121212 : 0xFFF2F2F2;
                break;
            case ERROR:
                discFill.setColor(0x38E57373);
                canvas.drawCircle(cx, cy, discR, discFill);
                ringPaint.setStrokeWidth(1.6f * effD);
                ringPaint.setColor(0xCCE57373);
                canvas.drawCircle(cx, cy, discR, ringPaint);
                glyphColor = 0xFFE57373;
                break;
            default:
                discFill.setColor(light ? 0x18000000 : 0x26FFFFFF);
                canvas.drawCircle(cx, cy, discR, discFill);
                ringPaint.setColor(light ? 0x26000000 : 0x38FFFFFF);
                canvas.drawCircle(cx, cy, discR, ringPaint);
                glyphColor = light ? 0xFF3A3A3A : 0xFFE2E2E2;
                break;
        }

        float glyphR = discR * 0.46f;
        float stroke = Math.max(glyphR * 0.26f, 1.8f * effD);
        Paint glyphPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        glyphPaint.setStyle(Paint.Style.STROKE);
        glyphPaint.setStrokeWidth(stroke);
        glyphPaint.setStrokeCap(Paint.Cap.ROUND);
        glyphPaint.setColor(glyphColor);

        float arcCy = cy + glyphR * 0.08f;
        RectF arcRect = new RectF(cx - glyphR, arcCy - glyphR, cx + glyphR, arcCy + glyphR);
        canvas.drawArc(arcRect, -52f, 284f, false, glyphPaint);
        canvas.drawLine(cx, arcCy - glyphR * 1.08f, cx, arcCy - glyphR * 0.12f, glyphPaint);
    }

    private static float[] cellSizeDp(Context ctx, Bundle options, float defaultW, float defaultH) {
        if (options == null) return new float[]{defaultW, defaultH};
        boolean landscape = ctx.getResources().getConfiguration().orientation == Configuration.ORIENTATION_LANDSCAPE;
        String wKey = landscape ? AppWidgetManager.OPTION_APPWIDGET_MAX_WIDTH : AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH;
        String hKey = landscape ? AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT : AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT;
        float w = options.getInt(wKey, 0);
        float h = options.getInt(hKey, 0);
        return new float[]{w > 0f ? w : defaultW, h > 0f ? h : defaultH};
    }

    public static RemoteViews buildMiniViews(Context ctx, JSONObject st, Bundle options) {
        StateKind kind = stateKindOf(st);
        boolean active = kind == StateKind.CONNECTED || kind == StateKind.CONNECTING;
        WidgetStyle style = loadStyle(ctx);
        float d = ctx.getResources().getDisplayMetrics().density;
        float[] sz = cellSizeDp(ctx, options, 60f, 60f);
        float cellW = sz[0], cellH = sz[1];
        float minDim = Math.min(cellW, cellH);
        float side = minDim < 110f ? Math.min(minDim, 60f) : minDim;
        float bias = (cellH > side && minDim < 110f) ? ICON_ROW_BIAS : 0.5f;

        RemoteViews rv = new RemoteViews(ctx.getPackageName(), R.layout.widget_mini);
        rv.setImageViewBitmap(
            R.id.wMiniBg,
            renderBoundedCardBitmap(cellW, cellH, side, side, d, style, bias, style.showStatusDot ? active : null, kind)
        );
        rv.setViewVisibility(R.id.wMiniIcon, View.GONE);
        rv.setViewVisibility(R.id.wMiniDot, View.GONE);
        rv.setOnClickPendingIntent(R.id.widgetMiniRoot, togglePi(ctx, 11));
        return rv;
    }

    public static RemoteViews buildToggleViews(Context ctx, JSONObject st, Bundle options) {
        StateKind kind = stateKindOf(st);
        boolean active = kind == StateKind.CONNECTED || kind == StateKind.CONNECTING;
        WidgetStyle style = loadStyle(ctx);
        float d = ctx.getResources().getDisplayMetrics().density;
        float[] sz = cellSizeDp(ctx, options, 140f, 60f);
        float cellW = sz[0], cellH = sz[1];
        float cardH = cellH < 120f ? Math.min(cellH, 60f) : cellH;
        float bias = cellH > cardH ? ICON_ROW_BIAS : 0.5f;
        float extraPx = Math.max((cellH - cardH) * d, 0f);
        int topPad = (int) (extraPx * bias);
        int botPad = (int) (extraPx - topPad);

        RemoteViews rv = new RemoteViews(ctx.getPackageName(), R.layout.widget_toggle);
        rv.setImageViewBitmap(
            R.id.wToggleBg,
            renderBoundedCardBitmap(cellW, cellH, cellW, cardH, d, style, bias, null, null)
        );
        rv.setViewPadding(R.id.wToggleContent, 0, topPad, 0, botPad);
        rv.setImageViewResource(R.id.wToggleSwitch, active ? R.drawable.ic_widget_switch_on : R.drawable.ic_widget_switch_off);
        rv.setOnClickPendingIntent(R.id.widgetToggleRoot, togglePi(ctx, 12));
        return rv;
    }

    public static RemoteViews buildStatusViews(Context ctx, JSONObject st, Bundle options) {
        StateKind kind = stateKindOf(st);
        boolean active = kind == StateKind.CONNECTED || kind == StateKind.CONNECTING;
        WidgetStyle style = loadStyle(ctx);
        float d = ctx.getResources().getDisplayMetrics().density;
        float[] sz = cellSizeDp(ctx, options, 220f, 64f);
        float cellW = sz[0], cellH = sz[1];
        float cardH = cellH < 120f ? Math.min(cellH, 64f) : cellH;
        float bias = cellH > cardH ? ICON_ROW_BIAS : 0.5f;
        float extraPx = Math.max((cellH - cardH) * d, 0f);
        int padH = (int) (14 * d);
        int baseV = (int) (8 * d);
        int topShift = (int) (extraPx * bias);
        int botShift = (int) (extraPx - topShift);

        RemoteViews rv = new RemoteViews(ctx.getPackageName(), R.layout.widget_status);
        rv.setImageViewBitmap(
            R.id.wStatusBg,
            renderBoundedCardBitmap(cellW, cellH, cellW, cardH, d, style, bias, null, null)
        );
        rv.setViewPadding(R.id.wStatusContent, padH, baseV + topShift, padH, baseV + botShift);
        rv.setViewVisibility(R.id.wStatusDot, style.showStatusDot ? View.VISIBLE : View.GONE);
        rv.setImageViewResource(R.id.wStatusDot, active ? R.drawable.bg_widget_dot_on : R.drawable.bg_widget_dot_off);
        rv.setImageViewResource(R.id.wStatusSwitch, active ? R.drawable.ic_widget_switch_on : R.drawable.ic_widget_switch_off);

        int titleColor = style.lightTheme ? Color.parseColor("#121212") : Color.parseColor("#F2F2F2");
        int subColor = style.lightTheme ? Color.parseColor("#99121212") : Color.parseColor("#B3F2F2F2");
        rv.setTextColor(R.id.wStatusSub, subColor);

        String label = st.optString("label", "");
        String err = st.optString("error", "");
        if (kind == StateKind.CONNECTED) {
            rv.setTextViewText(R.id.wStatusTitle, "Подключено");
            rv.setTextColor(R.id.wStatusTitle, titleColor);
            List<String> mods = new ArrayList<>();
            if (!st.optString("endpoint", "").isEmpty()) mods.add("VPN");
            if (!st.optString("dpi_preset", "").isEmpty()) mods.add("DPI");
            if (!st.optString("tgws_link", "").isEmpty()) mods.add("TG");
            mods.add("ИИ");
            String modStr = join(mods, " · ");
            String prof = label.isEmpty() ? modStr : label + " • " + modStr;
            rv.setTextViewText(R.id.wStatusSub, prof);
        } else if (kind == StateKind.CONNECTING) {
            rv.setTextViewText(R.id.wStatusTitle, "Подключение…");
            rv.setTextColor(R.id.wStatusTitle, titleColor);
            rv.setTextViewText(R.id.wStatusSub, label.isEmpty() ? "Bypass Rust" : label);
        } else if (kind == StateKind.ERROR) {
            rv.setTextViewText(R.id.wStatusTitle, "Ошибка");
            rv.setTextColor(R.id.wStatusTitle, Color.parseColor("#E57373"));
            rv.setTextViewText(R.id.wStatusSub, err);
        } else {
            rv.setTextViewText(R.id.wStatusTitle, "Отключено");
            rv.setTextColor(R.id.wStatusTitle, titleColor);
            rv.setTextViewText(R.id.wStatusSub, "Bypass Rust");
        }

        rv.setOnClickPendingIntent(R.id.wStatusSwitch, togglePi(ctx, 13));
        rv.setOnClickPendingIntent(R.id.wStatusTextBox, openAppPi(ctx));
        return rv;
    }

    private static String join(List<String> items, String sep) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < items.size(); i++) {
            if (i > 0) sb.append(sep);
            sb.append(items.get(i));
        }
        return sb.toString();
    }

    public static void updateAll(Context ctx) {
        try {
            AppWidgetManager mgr = AppWidgetManager.getInstance(ctx);
            JSONObject st = RustVpnService.statusJson();
            for (int id : mgr.getAppWidgetIds(new ComponentName(ctx, MiniWidgetProvider.class))) {
                mgr.updateAppWidget(id, buildMiniViews(ctx, st, mgr.getAppWidgetOptions(id)));
            }
            for (int id : mgr.getAppWidgetIds(new ComponentName(ctx, ToggleWidgetProvider.class))) {
                mgr.updateAppWidget(id, buildToggleViews(ctx, st, mgr.getAppWidgetOptions(id)));
            }
            for (int id : mgr.getAppWidgetIds(new ComponentName(ctx, StatusWidgetProvider.class))) {
                mgr.updateAppWidget(id, buildStatusViews(ctx, st, mgr.getAppWidgetOptions(id)));
            }
        } catch (Throwable ignored) {}
    }

    public static void showCustomizeDialog(Context ctx) {
        final float d = ctx.getResources().getDisplayMetrics().density;
        final WidgetStyle style = loadStyle(ctx);

        LinearLayout root = new LinearLayout(ctx);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setPadding((int) (20 * d), (int) (12 * d), (int) (20 * d), (int) (6 * d));

        FrameLayout previewBox = new FrameLayout(ctx);
        LinearLayout.LayoutParams pblp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, (int) (68 * d));
        pblp.bottomMargin = (int) (14 * d);
        previewBox.setLayoutParams(pblp);

        final ImageView previewBg = new ImageView(ctx);
        previewBg.setScaleType(ImageView.ScaleType.FIT_XY);

        LinearLayout previewContent = new LinearLayout(ctx);
        previewContent.setOrientation(LinearLayout.HORIZONTAL);
        previewContent.setGravity(Gravity.CENTER_VERTICAL);
        previewContent.setPadding((int) (16 * d), 0, (int) (16 * d), 0);

        final View previewDot = new View(ctx);
        previewDot.setBackgroundResource(R.drawable.bg_widget_dot_on);
        LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams((int) (8 * d), (int) (8 * d));
        dlp.setMarginEnd((int) (10 * d));
        previewDot.setLayoutParams(dlp);

        final TextView previewText = new TextView(ctx);
        previewText.setText("Bypass Rust • Smart");
        previewText.setTextSize(13f);
        previewText.setTypeface(null, Typeface.BOLD);
        previewText.setLayoutParams(new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        ImageView previewSwitch = new ImageView(ctx);
        previewSwitch.setImageResource(R.drawable.ic_widget_switch_on);
        previewSwitch.setLayoutParams(new LinearLayout.LayoutParams((int) (50 * d), (int) (27 * d)));

        previewContent.addView(previewDot);
        previewContent.addView(previewText);
        previewContent.addView(previewSwitch);
        previewBox.addView(previewBg, new FrameLayout.LayoutParams(-1, -1));
        previewBox.addView(previewContent, new FrameLayout.LayoutParams(-1, -1));
        root.addView(previewBox);

        final Runnable renderPreview = () -> {
            previewBg.setImageBitmap(renderCardBitmap((int) (280 * d), (int) (68 * d), d, style));
            previewDot.setVisibility(style.showStatusDot ? View.VISIBLE : View.GONE);
            previewText.setTextColor(style.lightTheme ? 0xFF121212 : 0xFFF2F2F2);
        };

        final TextView tvOpacity = new TextView(ctx);
        tvOpacity.setTextSize(12f);
        tvOpacity.setTextColor(0xFFAAAAAA);
        tvOpacity.setText("Непрозрачность фона: " + style.bgOpacity + "%");
        root.addView(tvOpacity);

        SeekBar sbOpacity = new SeekBar(ctx);
        sbOpacity.setMax(100);
        sbOpacity.setProgress(style.bgOpacity);
        sbOpacity.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar sb, int p, boolean fromUser) {
                style.bgOpacity = p;
                tvOpacity.setText("Непрозрачность фона: " + p + "%");
                renderPreview.run();
            }
            @Override public void onStartTrackingTouch(SeekBar sb) {}
            @Override public void onStopTrackingTouch(SeekBar sb) {}
        });
        root.addView(sbOpacity);

        final TextView tvRadius = new TextView(ctx);
        tvRadius.setTextSize(12f);
        tvRadius.setTextColor(0xFFAAAAAA);
        tvRadius.setPadding(0, (int) (8 * d), 0, 0);
        tvRadius.setText("Скругление углов: " + style.cornerDp + " dp");
        root.addView(tvRadius);

        SeekBar sbRadius = new SeekBar(ctx);
        sbRadius.setMax(24);
        sbRadius.setProgress(clamp(style.cornerDp - 8, 0, 24));
        sbRadius.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar sb, int p, boolean fromUser) {
                style.cornerDp = 8 + p;
                tvRadius.setText("Скругление углов: " + style.cornerDp + " dp");
                renderPreview.run();
            }
            @Override public void onStartTrackingTouch(SeekBar sb) {}
            @Override public void onStopTrackingTouch(SeekBar sb) {}
        });
        root.addView(sbRadius);

        addToggleRow(ctx, root, d, "Обводка рамки", style.showBorder, v -> { style.showBorder = v; renderPreview.run(); });
        addToggleRow(ctx, root, d, "Светлый фон (#E2E2E2)", style.lightTheme, v -> { style.lightTheme = v; renderPreview.run(); });
        addToggleRow(ctx, root, d, "Точка статуса", style.showStatusDot, v -> { style.showStatusDot = v; renderPreview.run(); });

        renderPreview.run();

        GradientDrawable cardBg = new GradientDrawable();
        cardBg.setColor(0xFF141414);
        cardBg.setCornerRadius(22 * d);
        cardBg.setStroke((int) Math.max(1f, d), 0xFF2A2A2A);

        LinearLayout card = new LinearLayout(ctx);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setBackground(cardBg);
        card.setPadding((int) (20 * d), (int) (18 * d), (int) (20 * d), (int) (18 * d));

        TextView tvTitle = new TextView(ctx);
        tvTitle.setText("Настройка виджетов");
        tvTitle.setTextColor(0xFFF5F5F5);
        tvTitle.setTextSize(17f);
        tvTitle.setTypeface(Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tlp.bottomMargin = (int) (10 * d);
        card.addView(tvTitle, tlp);

        root.setPadding(0, 0, 0, (int) (14 * d));
        card.addView(root);

        android.content.res.ColorStateList accentTint = android.content.res.ColorStateList.valueOf(0xFFEDEDED);
        if (Build.VERSION.SDK_INT >= 21) {
            sbOpacity.setProgressTintList(accentTint);
            sbOpacity.setThumbTintList(accentTint);
            sbRadius.setProgressTintList(accentTint);
            sbRadius.setThumbTintList(accentTint);
        }

        LinearLayout btns = new LinearLayout(ctx);
        btns.setOrientation(LinearLayout.HORIZONTAL);
        TextView btnCancel = makeWidgetDialogBtn(ctx, d, "Отмена", false);
        TextView btnSave = makeWidgetDialogBtn(ctx, d, "Сохранить", true);
        LinearLayout.LayoutParams blp1 = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        blp1.rightMargin = (int) (8 * d);
        LinearLayout.LayoutParams blp2 = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        btns.addView(btnCancel, blp1);
        btns.addView(btnSave, blp2);
        card.addView(btns);

        Dialog dlg = new Dialog(ctx);
        dlg.requestWindowFeature(android.view.Window.FEATURE_NO_TITLE);
        LinearLayout wrap = new LinearLayout(ctx);
        wrap.setOrientation(LinearLayout.VERTICAL);
        wrap.setPadding((int) (18 * d), (int) (18 * d), (int) (18 * d), (int) (18 * d));
        wrap.addView(card, new LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        dlg.setContentView(wrap);
        android.view.Window w = dlg.getWindow();
        if (w != null) {
            w.setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(Color.TRANSPARENT));
            w.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            w.setGravity(Gravity.CENTER);
        }
        btnCancel.setOnClickListener(v -> dlg.dismiss());
        btnSave.setOnClickListener(v -> {
            saveStyle(ctx, style);
            dlg.dismiss();
        });
        dlg.show();
    }

    private static TextView makeWidgetDialogBtn(Context ctx, float d, String label, boolean primary) {
        TextView tv = new TextView(ctx);
        tv.setText(label);
        tv.setGravity(Gravity.CENTER);
        tv.setTextSize(13.5f);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        tv.setPadding((int) (16 * d), (int) (11 * d), (int) (16 * d), (int) (11 * d));
        GradientDrawable bg = new GradientDrawable();
        bg.setCornerRadius(14 * d);
        if (primary) {
            tv.setTextColor(0xFF111111);
            bg.setColor(0xFFEDEDED);
        } else {
            tv.setTextColor(0xFFD8D8D8);
            bg.setColor(0xFF242424);
            bg.setStroke((int) Math.max(1f, d), 0xFF333333);
        }
        tv.setBackground(bg);
        return tv;
    }

    private interface BoolConsumer { void accept(boolean v); }

    private static void addToggleRow(Context ctx, LinearLayout root, float d, String label, boolean checked, BoolConsumer onChange) {
        LinearLayout row = new LinearLayout(ctx);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(0, (int) (6 * d), 0, (int) (2 * d));
        TextView tv = new TextView(ctx);
        tv.setText(label);
        tv.setTextSize(13f);
        tv.setTextColor(0xFFF2F2F2);
        tv.setLayoutParams(new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        Switch sw = new Switch(ctx);
        sw.setChecked(checked);
        sw.setOnCheckedChangeListener((b, isChecked) -> onChange.accept(isChecked));
        row.addView(tv);
        row.addView(sw);
        root.addView(row);
    }

    private static PendingIntent togglePi(Context ctx, int req) {
        Intent i = new Intent(ctx, ToggleWidgetProvider.class).setAction(ACTION_TOGGLE);
        return PendingIntent.getBroadcast(ctx, req, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private static PendingIntent openAppPi(Context ctx) {
        Intent i = new Intent(ctx, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        return PendingIntent.getActivity(ctx, 14, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    static void handleToggle(Context ctx) {
        JSONObject st = RustVpnService.statusJson();
        if (st.optBoolean("running", false) || st.optBoolean("connecting", false)) {
            ctx.startService(new Intent(ctx, RustVpnService.class).setAction(RustVpnService.ACTION_STOP));
        } else {
            Intent prep = VpnService.prepare(ctx);
            if (prep != null) {
                ctx.startActivity(new Intent(ctx, WidgetToggleActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            } else {
                Intent i = new Intent(ctx, RustVpnService.class).setAction(RustVpnService.ACTION_START);
                if (Build.VERSION.SDK_INT >= 26) ctx.startForegroundService(i);
                else ctx.startService(i);
            }
        }
        updateAll(ctx);
    }

    public static void requestPin(Context ctx, String kind) {
        if (Build.VERSION.SDK_INT >= 26) {
            AppWidgetManager mgr = AppWidgetManager.getInstance(ctx);
            if (mgr.isRequestPinAppWidgetSupported()) {
                Class<?> cls = "mini".equals(kind) ? MiniWidgetProvider.class
                    : "status".equals(kind) ? StatusWidgetProvider.class : ToggleWidgetProvider.class;
                boolean ok = mgr.requestPinAppWidget(new ComponentName(ctx, cls), null, null);
                if (!ok) {
                    Toast.makeText(ctx, "Лаунчер не позволил добавить виджет автоматически", Toast.LENGTH_SHORT).show();
                }
                return;
            }
        }
        Toast.makeText(ctx, "Зажми рабочий стол → Виджеты → Bypass Rust", Toast.LENGTH_LONG).show();
    }

    public static class ToggleWidgetProvider extends AppWidgetProvider {
        @Override public void onUpdate(Context ctx, AppWidgetManager mgr, int[] ids) {
            JSONObject st = RustVpnService.statusJson();
            for (int id : ids) mgr.updateAppWidget(id, buildToggleViews(ctx, st, mgr.getAppWidgetOptions(id)));
        }
        @Override public void onAppWidgetOptionsChanged(Context ctx, AppWidgetManager mgr, int id, Bundle opts) {
            mgr.updateAppWidget(id, buildToggleViews(ctx, RustVpnService.statusJson(), opts));
        }
        @Override public void onReceive(Context ctx, Intent i) {
            super.onReceive(ctx, i);
            if (ACTION_TOGGLE.equals(i.getAction())) handleToggle(ctx);
        }
    }

    public static class StatusWidgetProvider extends AppWidgetProvider {
        @Override public void onUpdate(Context ctx, AppWidgetManager mgr, int[] ids) {
            JSONObject st = RustVpnService.statusJson();
            for (int id : ids) mgr.updateAppWidget(id, buildStatusViews(ctx, st, mgr.getAppWidgetOptions(id)));
        }
        @Override public void onAppWidgetOptionsChanged(Context ctx, AppWidgetManager mgr, int id, Bundle opts) {
            mgr.updateAppWidget(id, buildStatusViews(ctx, RustVpnService.statusJson(), opts));
        }
    }

    public static class MiniWidgetProvider extends AppWidgetProvider {
        @Override public void onUpdate(Context ctx, AppWidgetManager mgr, int[] ids) {
            JSONObject st = RustVpnService.statusJson();
            for (int id : ids) mgr.updateAppWidget(id, buildMiniViews(ctx, st, mgr.getAppWidgetOptions(id)));
        }
        @Override public void onAppWidgetOptionsChanged(Context ctx, AppWidgetManager mgr, int id, Bundle opts) {
            mgr.updateAppWidget(id, buildMiniViews(ctx, RustVpnService.statusJson(), opts));
        }
    }

    public static class WidgetToggleActivity extends Activity {
        @Override
        protected void onCreate(Bundle savedInstanceState) {
            super.onCreate(savedInstanceState);
            Intent prep = VpnService.prepare(this);
            if (prep != null) startActivityForResult(prep, 201);
            else {
                Intent i = new Intent(this, RustVpnService.class).setAction(RustVpnService.ACTION_START);
                if (Build.VERSION.SDK_INT >= 26) startForegroundService(i);
                else startService(i);
                finish();
            }
        }

        @Override
        protected void onActivityResult(int req, int res, Intent data) {
            if (req == 201 && res == RESULT_OK) {
                Intent i = new Intent(this, RustVpnService.class).setAction(RustVpnService.ACTION_START);
                if (Build.VERSION.SDK_INT >= 26) startForegroundService(i);
                else startService(i);
            }
            finish();
        }
    }
}
