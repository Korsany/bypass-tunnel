package core;

public interface AppResolver {
    String resolveApp(long proto, String srcIp, long srcPort, String dstIp, long dstPort);
}
