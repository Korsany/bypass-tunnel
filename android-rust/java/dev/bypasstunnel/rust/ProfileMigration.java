package dev.bypasstunnel.rust;

import android.content.Context;
import android.content.SharedPreferences;

import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Locale;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;

/**
 * Built-in profiles live in files/builtin (read-only, replaced on every app
 * update). files/profiles holds only the user's own. run() also imports the data
 * of the Kotlin app once; it must be called before RustCore.nativeInit.
 * Nothing of the old data is deleted: replaced files go to files/legacy_profiles.
 */
public final class ProfileMigration {
    private static final String BASE_ASSET = "awg-configs-base.zip";
    private static final String MARKER = ".migrated_v1";

    private ProfileMigration() {}

    public static synchronized void run(Context ctx) {
        try {
            File root = ctx.getFilesDir();
            refreshBuiltins(ctx);
            // Without the built-ins we cannot tell them from the user's files.
            if (new File(root, MARKER).exists() || !new File(root, "builtin").isDirectory()) return;
            importProfiles(ctx, root);
            importSettings(ctx, root);
            importGames(ctx, root);
            write(new File(root, MARKER), new byte[] {'1'});
        } catch (Throwable e) {
            // No marker: the next start retries. Every step is safe to repeat.
            android.util.Log.e("BypassRust", "migration failed", e);
        }
    }

    /** Re-extracts the bundled set when the APK changed. */
    public static synchronized int refreshBuiltins(Context ctx) {
        File root = ctx.getFilesDir();
        File dir = new File(root, "builtin");
        File apk = new File(ctx.getPackageCodePath());
        String stamp = apk.length() + ":" + apk.lastModified();
        File stampFile = new File(dir, ".stamp");
        try {
            if (stampFile.exists() && stamp.equals(text(read(stampFile)))) return count(dir);
            File tmp = new File(root, "builtin.tmp");
            wipe(tmp);
            if (!tmp.mkdirs()) return count(dir);
            int n = 0;
            try (ZipInputStream zis = new ZipInputStream(ctx.getAssets().open(BASE_ASSET))) {
                ZipEntry e;
                while ((e = zis.getNextEntry()) != null) {
                    String name = e.isDirectory() ? "" : safeName(e.getName());
                    if (!name.contains("_1111") && !name.contains("_8888")) continue;
                    byte[] data = drain(zis);
                    if (!isProfile(data)) continue;
                    write(new File(tmp, name), data);
                    n++;
                }
            }
            if (n == 0) return count(dir); // broken asset: keep the old set
            write(new File(tmp, ".stamp"), stamp.getBytes(StandardCharsets.UTF_8));
            wipe(dir);
            if (!tmp.renameTo(dir)) throw new IOException("cannot install built-ins");
            return n;
        } catch (IOException e) {
            android.util.Log.e("BypassRust", "built-in profiles", e);
            return count(dir);
        }
    }

    public static boolean isBuiltin(Context ctx, String name) {
        return new File(new File(ctx.getFilesDir(), "builtin"), name).isFile()
            && !new File(new File(ctx.getFilesDir(), "profiles"), name).isFile();
    }

    /** First free "<name>_copy.conf". */
    public static String copyName(Context ctx, String name) {
        String stem = stem(name);
        File root = ctx.getFilesDir();
        for (int i = 1; ; i++) {
            String c = stem + (i == 1 ? "_copy" : "_copy" + i) + ".conf";
            if (!new File(root, "profiles/" + c).exists() && !new File(root, "builtin/" + c).exists()) return c;
        }
    }

    private static void importProfiles(Context ctx, File root) throws IOException {
        File profiles = new File(root, "profiles");
        File legacy = new File(root, "legacy_profiles");
        profiles.mkdirs();
        legacy.mkdirs();
        // Kotlin saved the choice as "<file path>::<profile name>".
        String old = ctx.getSharedPreferences("bypass_tunnel_prefs", Context.MODE_PRIVATE)
            .getString("selected_profile", "");
        int sep = old.indexOf("::");
        String selFile = sep < 0 ? "" : new File(old.substring(0, sep)).getName();
        String selEntry = sep < 0 ? "" : safeName(old.substring(sep + 2));
        String selected = null;

        File[] files = profiles.listFiles();
        if (files == null) throw new IOException("cannot list profiles");
        Arrays.sort(files);
        // Loose .conf files first, so zip entries cannot take their names.
        for (File f : files) {
            if (!f.isFile() || !f.getName().toLowerCase(Locale.ROOT).endsWith(".conf")) continue;
            byte[] data = read(f);
            String want = safeName(f.getName());
            File builtin = new File(root, "builtin/" + want);
            String now;
            if (builtin.isFile() && same(read(builtin), data)) {
                move(f, legacy); // an untouched copy of a built-in
                now = want;
            } else if (want.equals(f.getName()) && !builtin.isFile()) {
                now = want;
            } else {
                now = store(root, want, data);
                move(f, legacy);
            }
            if (f.getName().equals(selFile)) selected = now;
        }
        for (File f : files) {
            if (!f.isFile() || !f.getName().toLowerCase(Locale.ROOT).endsWith(".zip")) continue;
            try (ZipInputStream zis = new ZipInputStream(new FileInputStream(f))) {
                ZipEntry e;
                while ((e = zis.getNextEntry()) != null) {
                    if (e.isDirectory() || !e.getName().toLowerCase(Locale.ROOT).endsWith(".conf")) continue;
                    String want = safeName(e.getName());
                    String now = store(root, want, drain(zis));
                    if (f.getName().equals(selFile) && want.equals(selEntry)) selected = now;
                }
            }
            move(f, legacy);
        }
        if (selected != null) write(new File(root, ".migrated_selected"), selected.getBytes(StandardCharsets.UTF_8));
    }

    /** Saves a user's profile without overwriting anything; returns its name. */
    private static String store(File root, String want, byte[] data) throws IOException {
        File builtin = new File(root, "builtin/" + want);
        if (builtin.isFile() && same(read(builtin), data)) return want;
        String name = want;
        for (int i = 1; ; i++) {
            File dst = new File(root, "profiles/" + name);
            if (!new File(root, "builtin/" + name).isFile()) {
                if (!dst.exists()) {
                    write(dst, data);
                    return name;
                }
                if (same(read(dst), data)) return name;
            }
            name = stem(want) + (i == 1 ? "_my" : "_my" + i) + ".conf";
        }
    }

    private static final String[] STRINGS = {
        "routing_mode", "filter_mode", "blacklist_domains", "blacklist_apps", "whitelist_domains",
        "whitelist_apps", "ai_custom_domains", "ai_apps", "ai_dns_mode", "ai_dns_provider",
        "doh_endpoints", "tgws_addr", "tgws_cf_workers", "dpi_addr", "ext_socks_addr", "ext_socks_mode"
    };
    private static final String[] BOOLS = {
        "enable_ai", "ai_svc_chatgpt", "ai_svc_claude", "ai_svc_gemini", "ai_svc_others", "ai_svc_apps",
        "ai_plain_first", "ai_quic_drop", "ai_fallback_awg", "ai_route_awg", "enable_awg",
        "awg_auto_select", "awg_check_loc", "enable_doh", "enable_supercell_dns", "enable_tgws",
        "enable_dpi", "bypass_lan"
    };

    private static void importSettings(Context ctx, File root) throws Exception {
        SharedPreferences p = ctx.getSharedPreferences("bypass_tunnel_settings", Context.MODE_PRIVATE);
        String secret = p.getString("tgws_secret", "");
        SharedPreferences vpn = ctx.getSharedPreferences("rust_vpn", Context.MODE_PRIVATE);
        if (!secret.isEmpty() && vpn.getString("tg_secret", "").isEmpty()) {
            vpn.edit().putString("tg_secret", secret).apply(); // keeps the Telegram proxy link valid
        }
        File out = new File(root, "settings.json");
        File sel = new File(root, ".migrated_selected");
        if (out.exists() || (p.getAll().isEmpty() && !sel.exists())) return;
        JSONObject j = new JSONObject();
        for (String k : STRINGS) if (p.contains(k)) j.put(k, p.getString(k, ""));
        for (String k : BOOLS) if (p.contains(k)) j.put(k, p.getBoolean(k, false));
        String dpi = p.getString("dpi_preset_or_args", "auto_chain");
        // Same rule as the Kotlin app: the old default means "never chosen".
        if ("fake_ttl4_r6".equals(dpi) && !p.getBoolean("dpi_chain_offered", false)) dpi = "auto_chain";
        j.put("dpi_preset_or_args", dpi);
        // Raw args: the Rust side turns them into a user strategy.
        j.put("dpi_selected_strategy", dpi.startsWith("-") || dpi.contains(" ") ? "auto_chain" : dpi);
        // The YouTube/Discord lists are read-only now: keep the user's additions.
        StringBuilder extra = new StringBuilder(p.getString("dpi_extra_domains", ""));
        addOwn(extra, p.getString("dpi_yt_domains", ""), "youtube.com youtu.be ytimg.com googlevideo.com "
            + "youtubei.googleapis.com youtube.googleapis.com youtube-nocookie.com ggpht.com");
        addOwn(extra, p.getString("dpi_dc_domains", ""), "discord.com discordapp.com discordapp.net "
            + "discord.gg discord.media discordcdn.com discord.co discordstatus.com dis.gd");
        j.put("dpi_extra_domains", extra.toString());
        if (sel.exists()) j.put("selected_profile", text(read(sel)));
        write(out, j.toString().getBytes(StandardCharsets.UTF_8));
    }

    private static void addOwn(StringBuilder out, String saved, String defaults) {
        String known = " " + defaults + " ";
        for (String d : saved.split("[,;\\s]+")) {
            if (!d.isEmpty() && !known.contains(" " + d + " ")) out.append(out.length() > 0 ? "\n" : "").append(d);
        }
    }

    private static void importGames(Context ctx, File root) throws IOException {
        String fruit = ctx.getSharedPreferences("fruit_ninja_save", Context.MODE_PRIVATE).getString("state", "");
        File fruitFile = new File(root, "fruit_ninja_full.sav");
        if (!fruit.isEmpty() && !fruitFile.exists()) write(fruitFile, fruit.getBytes(StandardCharsets.UTF_8));
        SharedPreferences pipes = ctx.getSharedPreferences("ai_tokens", Context.MODE_PRIVATE);
        File pipesFile = new File(root, "puzzle.json");
        if (!pipes.getAll().isEmpty() && !pipesFile.exists()) {
            String json = "{\"level\":" + pipes.getInt("level", 1) + ",\"tokens\":" + pipes.getInt("tokens", 0) + "}";
            write(pipesFile, json.getBytes(StandardCharsets.UTF_8));
        }
    }

    /** Mirrors AppStore::sanitize_name in state.rs. */
    static String safeName(String raw) {
        String base = raw.substring(Math.max(raw.lastIndexOf('/'), raw.lastIndexOf('\\')) + 1);
        if (base.toLowerCase(Locale.ROOT).endsWith(".conf")) base = base.substring(0, base.length() - 5);
        StringBuilder s = new StringBuilder();
        base.codePoints()
            .filter(c -> Character.isLetterOrDigit(c) || c == '.' || c == '_' || c == '-' || c == ' ')
            .forEach(s::appendCodePoint);
        String stem = s.toString().trim();
        return (stem.isEmpty() ? "profile" : stem) + ".conf";
    }

    private static String stem(String name) {
        return name.endsWith(".conf") ? name.substring(0, name.length() - 5) : name;
    }

    private static boolean isProfile(byte[] data) {
        String t = text(data);
        return t.contains("[Interface]") && t.contains("[Peer]");
    }

    /** Line endings and outer blank space do not make a profile "edited". */
    private static boolean same(byte[] a, byte[] b) {
        return text(a).replace("\r", "").trim().equals(text(b).replace("\r", "").trim());
    }

    private static String text(byte[] b) {
        return new String(b, StandardCharsets.UTF_8);
    }

    private static byte[] drain(InputStream in) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] buf = new byte[4096];
        for (int n; (n = in.read(buf)) > 0; ) out.write(buf, 0, n);
        return out.toByteArray();
    }

    private static byte[] read(File f) throws IOException {
        try (InputStream in = new FileInputStream(f)) {
            return drain(in);
        }
    }

    private static void write(File f, byte[] data) throws IOException {
        File tmp = new File(f.getPath() + ".tmp");
        try (FileOutputStream out = new FileOutputStream(tmp)) {
            out.write(data);
            out.getFD().sync();
        }
        if (!tmp.renameTo(f)) throw new IOException("cannot write " + f);
    }

    private static void move(File f, File dir) throws IOException {
        File dst = new File(dir, f.getName());
        for (int i = 2; dst.exists(); i++) dst = new File(dir, i + "_" + f.getName());
        if (!f.renameTo(dst)) throw new IOException("cannot move " + f);
    }

    private static int count(File dir) {
        String[] n = dir.list((d, name) -> name.endsWith(".conf"));
        return n == null ? 0 : n.length;
    }

    private static void wipe(File dir) {
        File[] files = dir.listFiles();
        if (files != null) for (File f : files) f.delete();
        dir.delete();
    }
}
