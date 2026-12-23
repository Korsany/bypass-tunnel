package dev.bypasstunnel.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.Toast
import androidx.fragment.app.Fragment
import core.Core
import dev.bypasstunnel.app.databinding.FragmentHelpBinding

class HelpFragment : Fragment() {
    private var _binding: FragmentHelpBinding? = null
    private val binding get() = _binding!!

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentHelpBinding.inflate(inflater, container, false)
        return binding.root
    }

    private var easterTaps = 0
    private var lastTapMs = 0L

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        binding.btnCopyWorkerCode.setOnClickListener {
            val cm = requireContext().getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            cm.setPrimaryClip(ClipData.newPlainText("cf-worker.js", FLOWSEAL_WORKER_JS))
            Toast.makeText(requireContext(), "Код Cloudflare Worker скопирован", Toast.LENGTH_SHORT).show()
        }

        binding.btnOpenFlowsealGuide.setOnClickListener {
            runCatching {
                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(FLOWSEAL_GUIDE_URL)))
            }.onFailure {
                Toast.makeText(requireContext(), "Не удалось открыть браузер", Toast.LENGTH_SHORT).show()
            }
        }

        binding.tvEngineInfo.setOnClickListener {
            val now = System.currentTimeMillis()
            easterTaps = if (now - lastTapMs <= 1500L) easterTaps + 1 else 1
            lastTapMs = now
            if (easterTaps >= 5) {
                easterTaps = 0
                runCatching {
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(FRUIT_NINJA_URL)))
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        _binding?.tvEngineInfo?.text = buildString {
            appendLine("engine: Go + amneziawg-go/v3 + ciadpi v17.3 (CGo)")
            appendLine("mode:   ${Core.currentMode()}")
            appendLine("awg:    ${if (Core.isRunning()) "up (${Core.currentProfile()})" else "down"}")
            appendLine("doh:    ${if (Core.isDoHRunning()) "up" else "down"}")
            appendLine("tgws:   ${if (Core.isTGWSRunning()) "up" else "down"}")
            appendLine("dpi:    ${if (Core.isDPIRunning()) "up (${Core.dpiActivePreset()})" else "down"}")
        }.trim()
    }

    override fun onDestroyView() {
        super.onDestroyView()
        _binding = null
    }

    companion object {
        private const val FLOWSEAL_GUIDE_URL =
            "https://github.com/Flowseal/tg-ws-proxy/blob/main/docs/RU/CfWorker.md"
        private const val FRUIT_NINJA_URL =
            "https://github.com/Korsany/fruit-ninja-rust"

        private const val FLOWSEAL_WORKER_JS = """import { connect } from "cloudflare:sockets";

function toBytes(data) {
	if (data instanceof ArrayBuffer) return new Uint8Array(data);
	if (typeof data === "string") return new TextEncoder().encode(data);
	if (data && typeof data.arrayBuffer === "function") {
		return data.arrayBuffer().then((ab) => new Uint8Array(ab));
	}
	return new Uint8Array();
}

export default {
	async fetch(request) {
		if ((request.headers.get("Upgrade") || "").toLowerCase() !== "websocket") {
			return new Response("Expected websocket", { status: 426 });
		}
		const url = new URL(request.url);
		if (url.pathname !== "/apiws") {
			return new Response("Not found", { status: 404 });
		}
		const dst = url.searchParams.get("dst");
		const pair = new WebSocketPair();
		const client = pair[0];
		const server = pair[1];
		server.accept();

		const socket = connect({ hostname: dst, port: 443 });
		const tcpReader = socket.readable.getReader();
		const tcpWriter = socket.writable.getWriter();

		server.addEventListener("message", async (event) => {
			try {
				await tcpWriter.write(await toBytes(event.data));
			} catch {
				try { server.close(1011, "tcp write failed"); } catch {}
			}
		});

		server.addEventListener("close", async () => {
			try { await tcpWriter.close(); } catch {}
			try { socket.close(); } catch {}
		});

		(async () => {
			try {
				while (true) {
					const { value, done } = await tcpReader.read();
					if (done) break;
					if (value) server.send(value);
				}
			} catch {
			} finally {
				try { server.close(); } catch {}
				try { tcpReader.releaseLock(); } catch {}
				try { socket.close(); } catch {}
			}
		})();

		return new Response(null, { status: 101, webSocket: client });
	},
};
"""
    }
}
