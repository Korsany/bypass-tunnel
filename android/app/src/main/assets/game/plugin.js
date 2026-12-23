// Сохранения и вибрация для веб-версии и Android WebView (см. src/platform.rs)
miniquad_add_plugin({
  name: "fruit",
  register_plugin: function (imports) {
    const bytes = (ptr, len) => new Uint8Array(wasm_memory.buffer, ptr, len);
    imports.env.fruit_save = (ptr, len) => {
      try {
        const text = new TextDecoder().decode(bytes(ptr, len));
        if (window.AndroidStore && typeof window.AndroidStore.save === "function") {
          window.AndroidStore.save(text);
        }
        try { localStorage.setItem("fruit_ninja", text); } catch (e) {}
      } catch (e) {}
    };
    imports.env.fruit_load = (ptr, cap) => {
      try {
        let raw = "";
        if (window.AndroidStore && typeof window.AndroidStore.load === "function") {
          raw = window.AndroidStore.load() || "";
        }
        if (!raw) {
          try { raw = localStorage.getItem("fruit_ninja") || ""; } catch (e) {}
        }
        const data = new TextEncoder().encode(raw).slice(0, cap);
        bytes(ptr, data.length).set(data);
        return data.length;
      } catch (e) { return 0; }
    };
    imports.env.fruit_vibrate = (ms) => {
      try {
        if (window.AndroidStore && typeof window.AndroidStore.vibrate === "function") {
          window.AndroidStore.vibrate(ms | 0);
        } else if (navigator.vibrate) {
          navigator.vibrate(ms);
        }
      } catch (e) {}
    };
  },
});
