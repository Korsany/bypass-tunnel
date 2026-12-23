package dev.bypasstunnel.app

/**
 * Lossless editor for common WireGuard / AmneziaWG INI fields.
 * Unknown keys (PrivateKey, PublicKey, PresharedKey, H1..H4, I1..I5, AWG 3.x keys)
 * and comments are preserved verbatim when writing fields back.
 */
object ConfEditor {
    data class Fields(
        val address: String = "",
        val dns: String = "",
        val mtu: String = "",
        val jc: String = "",
        val jmin: String = "",
        val jmax: String = "",
        val s1: String = "",
        val s2: String = "",
        val endpoint: String = "",
        val allowedIps: String = "",
        val keepalive: String = "",
    )

    fun parse(raw: String): Fields {
        var section = ""
        val iface = mutableMapOf<String, String>()
        val peer = mutableMapOf<String, String>()

        for (line in raw.lineSequence()) {
            val trimmed = line.trim()
            if (trimmed.isEmpty() || trimmed.startsWith("#") || trimmed.startsWith(";")) continue
            if (trimmed.startsWith("[") && trimmed.endsWith("]")) {
                section = trimmed.substring(1, trimmed.length - 1).trim().lowercase()
                continue
            }
            val eq = trimmed.indexOf('=')
            if (eq <= 0) continue
            val key = trimmed.substring(0, eq).trim().lowercase()
            val value = trimmed.substring(eq + 1).trim()
            when (section) {
                "interface" -> iface[key] = value
                "peer" -> peer[key] = value
            }
        }

        return Fields(
            address = iface["address"].orEmpty(),
            dns = iface["dns"].orEmpty(),
            mtu = iface["mtu"].orEmpty(),
            jc = iface["jc"].orEmpty(),
            jmin = iface["jmin"].orEmpty(),
            jmax = iface["jmax"].orEmpty(),
            s1 = iface["s1"].orEmpty(),
            s2 = iface["s2"].orEmpty(),
            endpoint = peer["endpoint"].orEmpty(),
            allowedIps = peer["allowedips"].orEmpty(),
            keepalive = peer["persistentkeepalive"].orEmpty(),
        )
    }

    fun apply(raw: String, fields: Fields): String {
        val ifaceUpdates = linkedMapOf(
            "Address" to fields.address.trim(),
            "DNS" to fields.dns.trim(),
            "MTU" to fields.mtu.trim(),
            "Jc" to fields.jc.trim(),
            "Jmin" to fields.jmin.trim(),
            "Jmax" to fields.jmax.trim(),
            "S1" to fields.s1.trim(),
            "S2" to fields.s2.trim(),
        )
        val peerUpdates = linkedMapOf(
            "Endpoint" to fields.endpoint.trim(),
            "AllowedIPs" to fields.allowedIps.trim(),
            "PersistentKeepalive" to fields.keepalive.trim(),
        )

        val ifaceWritten = mutableSetOf<String>()
        val peerWritten = mutableSetOf<String>()
        val out = mutableListOf<String>()
        var currentSection = ""

        fun flushSectionExtras(section: String) {
            when (section) {
                "interface" -> {
                    for ((k, v) in ifaceUpdates) {
                        if (k.lowercase() !in ifaceWritten && v.isNotEmpty()) {
                            out.add("$k = $v")
                        }
                    }
                }
                "peer" -> {
                    for ((k, v) in peerUpdates) {
                        if (k.lowercase() !in peerWritten && v.isNotEmpty()) {
                            out.add("$k = $v")
                        }
                    }
                }
            }
        }

        val lines = raw.replace("\r\n", "\n").split("\n")
        for (line in lines) {
            val trimmed = line.trim()
            if (trimmed.startsWith("[") && trimmed.endsWith("]")) {
                flushSectionExtras(currentSection)
                currentSection = trimmed.substring(1, trimmed.length - 1).trim().lowercase()
                out.add(line)
                continue
            }

            if (trimmed.isNotEmpty() && !trimmed.startsWith("#") && !trimmed.startsWith(";")) {
                val eq = trimmed.indexOf('=')
                if (eq > 0) {
                    val key = trimmed.substring(0, eq).trim()
                    val keyLower = key.lowercase()
                    val updates = when (currentSection) {
                        "interface" -> ifaceUpdates
                        "peer" -> peerUpdates
                        else -> null
                    }
                    val written = when (currentSection) {
                        "interface" -> ifaceWritten
                        "peer" -> peerWritten
                        else -> null
                    }
                    if (updates != null && written != null) {
                        val match = updates.entries.firstOrNull { it.key.lowercase() == keyLower }
                        if (match != null) {
                            written.add(keyLower)
                            if (match.value.isNotEmpty()) {
                                out.add("${match.key} = ${match.value}")
                            }
                            continue
                        }
                    }
                }
            }

            out.add(line)
        }

        flushSectionExtras(currentSection)
        return out.joinToString("\n").trimEnd() + "\n"
    }
}
