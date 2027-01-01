package core;

/**
 * Pure-Rust core bridge replacing gobind's core.aar in rustcore builds.
 * All native methods live in libbypass_rust.so (core_jni.rs).
 */
public final class Core {
    static {
        System.loadLibrary("bypass_rust");
    }

    private Core() {}

    public static native String parseAwgConfigJSON(String name, String configText) throws Exception;
    public static native String resolveEndpoint(String endpoint) throws Exception;
    public static native String startDoH(String listenAddr, String endpointsCSV, Protector protector) throws Exception;
    public static native boolean isDoHRunning();
    public static native String startTGWS(String listenAddr, String secretHex, String cfWorkersCSV, Protector protector) throws Exception;
    public static native void startDPI(String listenAddr, String presetOrArgs, String socketDir, Protector protector) throws Exception;
    public static native boolean isDPIRunning();
    public static native String dpiActivePreset();
    public static native String dpiPresetsJSON() throws Exception;
    public static native String dpiCandidateStrategiesJSON(String sni);
    public static native String dpiGenerateStrategiesJSON(String optsJSON);
    public static native String verifyDPIStrategyJSON(String presetOrArgs, String serviceID, String listenAddr, String cacheDir, Protector protector);
    public static native String verifyDPITargetsJSON(String presetOrArgs, String targetsJSON, String listenAddr, String cacheDir, long timeoutMs, Protector protector);
    public static native String autoSelectDPIForServiceJSON(String serviceID, String listenAddr, String cacheDir, Protector protector);
    public static native String autoSelectDPIJSON(String listenAddr, String socketDir, long timeoutMs, Protector protector) throws Exception;
    public static native String getPolicyJSON(String mode) throws Exception;
    public static native void setPolicyJSON(String policyJSON) throws Exception;
    public static native String probeServicesJSON(String socks5Addr, long timeoutMs, Protector protector) throws Exception;
    public static native String generateWarpConfigJSON(String profileType, String dnsPreset, boolean includeIPv6, Protector protector) throws Exception;
    public static native void startAWGNetstack(String name, String configText, String resolvedEndpoint, Protector protector) throws Exception;
    public static native void startRouter(long tunFD, long mtu, String upstreamDNS, Protector protector, AppResolver appResolver) throws Exception;
    public static native void stop() throws Exception;
    public static native boolean isRunning();
    public static native boolean isAWGRunning();
    public static native boolean isRouterRunning();
    public static native long awgHandshakeAgeSec();
    public static native void setAWGKeepalivePaused(boolean paused);
    public static native void checkAWGHealth(long timeoutMs) throws Exception;
    public static native String probeAWGTraceJSON(long timeoutMs);
    public static native double speedTestAWG(String name, String configText, String resolvedEndpoint, Protector protector) throws Exception;
    public static native void setAIConfig(boolean plainFirst, String preferredProviderID);
    public static native String activeAIDNSProvider();
    public static native void clearAIDNSCache();
    public static native String selectBestAIDNSJSON(String testDomain, Protector protector);
    public static native String probeAIHostsJSON(String hostsCSV, long timeoutMs, Protector protector);
    public static native void setExternalSOCKS(String addr, String mode);
    public static native void setFlowLogEnabled(boolean enabled);
    public static native String getFlowLogJSON();
    public static native void clearFlowLog();
    public static native String trafficJSON();
}
