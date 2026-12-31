package dev.bypasstunnel.rust;

public final class RustCore {
    static {
        System.loadLibrary("bypass_rust");
    }

    private RustCore() {}

    public static native void nativeInit(String dataDir);
    public static native void nativeGlCreated();
    public static native void nativeUploadIcon(int id, int w, int h, byte[] alpha);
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
