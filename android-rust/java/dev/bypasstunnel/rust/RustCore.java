package dev.bypasstunnel.rust;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import android.graphics.Typeface;

public final class RustCore {
    static {
        System.loadLibrary("bypass_rust");
    }

    private static final Paint PAINT_REG = makePaint(false);
    private static final Paint PAINT_BOLD = makePaint(true);
    private static final Rect BOUNDS = new Rect();

    private RustCore() {}

    private static Paint makePaint(boolean bold) {
        Paint p = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.SUBPIXEL_TEXT_FLAG);
        p.setTypeface(bold ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
        p.setColor(0xFFFFFFFF);
        return p;
    }

    // Called from Rust GL thread on glyph cache miss; uses the phone's exact native system font (MiSans / Roboto / etc.).
    public static byte[] rasterizeGlyph(int codepoint, float px, boolean bold, int[] metrics) {
        Paint p = bold ? PAINT_BOLD : PAINT_REG;
        p.setTextSize(px);
        String s = new String(Character.toChars(codepoint));
        float adv = p.measureText(s);
        p.getTextBounds(s, 0, s.length(), BOUNDS);
        int bw = BOUNDS.width();
        int bh = BOUNDS.height();
        metrics[4] = Math.round(adv * 64f);
        if (bw <= 0 || bh <= 0) {
            metrics[0] = 0;
            metrics[1] = 0;
            metrics[2] = 0;
            metrics[3] = 0;
            return new byte[0];
        }
        int w = bw + 2;
        int h = bh + 2;
        metrics[0] = w;
        metrics[1] = h;
        metrics[2] = BOUNDS.left - 1;
        metrics[3] = -(BOUNDS.bottom + 1);
        Bitmap bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(bmp);
        c.drawText(s, -BOUNDS.left + 1, -BOUNDS.top + 1, p);
        int[] pixels = new int[w * h];
        bmp.getPixels(pixels, 0, w, 0, 0, w, h);
        bmp.recycle();
        byte[] alpha = new byte[pixels.length];
        for (int i = 0; i < pixels.length; i++) {
            alpha[i] = (byte) ((pixels[i] >>> 24) & 0xFF);
        }
        return alpha;
    }

    public static native void nativeInit(String dataDir);
    public static native void nativeGlCreated();
    public static native void nativeUploadIcon(int id, int w, int h, byte[] alpha);
    public static native void nativeUploadAppIcon(String pkg, int w, int h, byte[] rgba);
    public static native void nativeGlResize(int w, int h, float density);
    public static native boolean nativeGlDraw(float dt);
    public static native boolean nativeTouch(int action, float x, float y);
    public static native String nativeTakeAction();
    public static native boolean nativeOnBack();
    public static native void nativeSetVpnJson(String json);
    public static native void nativeSetEvent(String kind, String payload);

    public static native String nativeHandleCmd(String cmd, String argsJson);
    public static native String nativeGetSettingsJson();
    public static native String nativeBuildPolicyJson(String baseJson);
    public static native String nativeGetProfileConf(String name);
    public static native String nativeSaveProfile(String name, String content);
}
