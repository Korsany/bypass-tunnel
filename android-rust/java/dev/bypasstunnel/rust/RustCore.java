package dev.bypasstunnel.rust;

public final class RustCore {
    static {
        System.loadLibrary("bypass_rust");
    }

    private RustCore() {}

    public static native void nativeInit(String dataDir);
    public static native String nativeGetHtml();
    public static native String nativeHandleCmd(String cmd, String argsJson);
    public static native String nativeGetSettingsJson();
    public static native String nativeBuildPolicyJson(String baseJson);
    public static native String nativeGetProfileConf(String name);
    public static native String nativeSaveProfile(String name, String content);
}
