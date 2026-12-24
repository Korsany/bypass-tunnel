"""Bypass Tunnel anonymous telemetry, feedback API, and password-protected admin UI.

Pure Python 3.11 stdlib WSGI + SQLite3 (WAL mode). No external dependencies.
Stores ONLY anonymous aggregate settings (no IPs, no domains, no keys, no PII).
"""
from __future__ import annotations

import hashlib
import hmac
import html
import json
import os
import re
import secrets
import sqlite3
import threading
import time
from http.cookies import SimpleCookie
from urllib.parse import parse_qs

BASE_DIR = os.path.dirname(os.path.abspath(__file__))
DATA_DIR = os.environ.get("BYPASS_DATA_DIR") or os.path.join(os.path.dirname(BASE_DIR), "data")
DB_PATH = os.path.join(DATA_DIR, "bypass.db")
AUTH_PATH = os.path.join(DATA_DIR, "admin_auth.json")

SESSION_COOKIE = "bt_admin"
SESSION_TTL = 7 * 24 * 3600
MAX_BODY_BYTES = 8192

ALLOWED_ROUTING = {"smart", "awg_all", "dpi_only", "custom"}
ALLOWED_FILTER = {"blacklist", "whitelist"}
ALLOWED_KINDS = {"bug", "idea", "review"}
ALLOWED_PRESETS = {
    "", "custom", "general_alt12", "general_alt11", "general_alt10",
    "general_alt8", "general_alt6", "general_alt2", "general",
    "auto_fallback", "direct",
}
INSTALL_ID_RE = re.compile(r"^[a-f0-9-]{8,64}$")
VERSION_RE = re.compile(r"^[0-9A-Za-z._-]{1,24}$")

_init_lock = threading.Lock()
_initialized = False

# Lightweight in-memory rate limit (per anonymous bucket, never persisted).
_rate_lock = threading.Lock()
_rate_hits: dict[str, list[float]] = {}


def _rate_ok(bucket: str, limit: int, window_sec: float) -> bool:
    now = time.monotonic()
    with _rate_lock:
        arr = [t for t in _rate_hits.get(bucket, []) if now - t < window_sec]
        if len(arr) >= limit:
            _rate_hits[bucket] = arr
            return False
        arr.append(now)
        _rate_hits[bucket] = arr
        if len(_rate_hits) > 4096:
            _rate_hits.clear()
        return True


def _connect() -> sqlite3.Connection:
    os.makedirs(DATA_DIR, exist_ok=True)
    conn = sqlite3.connect(DB_PATH, timeout=10)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA journal_mode=WAL")
    conn.execute("PRAGMA busy_timeout=5000")
    return conn


def _ensure_db() -> None:
    global _initialized
    if _initialized:
        return
    with _init_lock:
        if _initialized:
            return
        with _connect() as conn:
            conn.executescript(
                """
                CREATE TABLE IF NOT EXISTS users (
                    install_id TEXT PRIMARY KEY,
                    app_version TEXT NOT NULL DEFAULT '',
                    android_sdk INTEGER NOT NULL DEFAULT 0,
                    android_rel TEXT NOT NULL DEFAULT '',
                    device TEXT NOT NULL DEFAULT '',
                    lang TEXT NOT NULL DEFAULT '',
                    routing_mode TEXT NOT NULL DEFAULT 'smart',
                    filter_mode TEXT NOT NULL DEFAULT 'blacklist',
                    enable_awg INTEGER NOT NULL DEFAULT 1,
                    awg_auto INTEGER NOT NULL DEFAULT 1,
                    enable_doh INTEGER NOT NULL DEFAULT 1,
                    enable_dpi INTEGER NOT NULL DEFAULT 0,
                    enable_tgws INTEGER NOT NULL DEFAULT 0,
                    dpi_preset TEXT NOT NULL DEFAULT '',
                    bl_apps_cnt INTEGER NOT NULL DEFAULT 0,
                    wl_apps_cnt INTEGER NOT NULL DEFAULT 0,
                    ai_apps_cnt INTEGER NOT NULL DEFAULT 0,
                    first_seen INTEGER NOT NULL,
                    last_seen INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS feedback (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    install_id TEXT NOT NULL DEFAULT '',
                    app_version TEXT NOT NULL DEFAULT '',
                    kind TEXT NOT NULL DEFAULT 'review',
                    rating INTEGER NOT NULL DEFAULT 0,
                    message TEXT NOT NULL,
                    is_read INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS sessions (
                    token_hash TEXT PRIMARY KEY,
                    created_at INTEGER NOT NULL,
                    expires_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_users_last_seen ON users(last_seen);
                CREATE INDEX IF NOT EXISTS idx_feedback_created ON feedback(created_at DESC);
                """
            )
            for col in (
                "android_rel TEXT NOT NULL DEFAULT ''",
                "device TEXT NOT NULL DEFAULT ''",
                "lang TEXT NOT NULL DEFAULT ''",
            ):
                try:
                    conn.execute(f"ALTER TABLE users ADD COLUMN {col}")
                except sqlite3.OperationalError:
                    pass
        _initialized = True


def _load_admin_auth() -> dict[str, str] | None:
    if not os.path.exists(AUTH_PATH):
        return None
    try:
        with open(AUTH_PATH, "r", encoding="utf-8") as f:
            return json.load(f)
    except Exception:
        return None


def _verify_password(password: str) -> bool:
    auth = _load_admin_auth()
    if not auth:
        return False
    salt = bytes.fromhex(auth["salt"])
    expected = bytes.fromhex(auth["hash"])
    derived = hashlib.scrypt(password.encode("utf-8"), salt=salt, n=16384, r=8, p=1, dklen=32)
    return hmac.compare_digest(derived, expected)


def _hash_token(token: str) -> str:
    return hashlib.sha256(token.encode("utf-8")).hexdigest()


def _get_cookie(environ: dict, name: str) -> str:
    raw = environ.get("HTTP_COOKIE", "")
    if not raw:
        return ""
    jar = SimpleCookie()
    try:
        jar.load(raw)
    except Exception:
        return ""
    m = jar.get(name)
    return m.value if m else ""


def _is_authenticated(environ: dict) -> bool:
    token = _get_cookie(environ, SESSION_COOKIE)
    if not token or len(token) < 20:
        return False
    th = _hash_token(token)
    now = int(time.time())
    with _connect() as conn:
        row = conn.execute("SELECT expires_at FROM sessions WHERE token_hash = ?", (th,)).fetchone()
        if not row or row["expires_at"] < now:
            if row:
                conn.execute("DELETE FROM sessions WHERE token_hash = ?", (th,))
            return False
    return True


def _read_body(environ: dict) -> bytes:
    try:
        length = int(environ.get("CONTENT_LENGTH") or 0)
    except ValueError:
        return b""
    if length <= 0 or length > MAX_BODY_BYTES:
        return b""
    return environ["wsgi.input"].read(length)


def _resp(start_response, status: str, body: bytes, content_type: str, extra_headers=None):
    headers = [
        ("Content-Type", content_type),
        ("Content-Length", str(len(body))),
        ("X-Content-Type-Options", "nosniff"),
        ("X-Frame-Options", "DENY"),
        ("Referrer-Policy", "no-referrer"),
        ("Cache-Control", "no-store"),
    ]
    if extra_headers:
        headers.extend(extra_headers)
    start_response(status, headers)
    return [body]


def _json(start_response, status: str, payload: dict):
    return _resp(start_response, status, json.dumps(payload, ensure_ascii=False).encode("utf-8"), "application/json; charset=utf-8")


def _redirect(start_response, location: str, extra_headers=None):
    headers = [("Location", location)]
    if extra_headers:
        headers.extend(extra_headers)
    return _resp(start_response, "303 See Other", b"", "text/plain; charset=utf-8", headers)


def _clamp_int(val, lo: int, hi: int, default: int = 0) -> int:
    try:
        return max(lo, min(hi, int(val)))
    except Exception:
        return default


def _handle_ping(environ: dict, start_response):
    body = _read_body(environ)
    if not body:
        return _json(start_response, "400 Bad Request", {"ok": False, "error": "empty body"})
    try:
        data = json.loads(body.decode("utf-8"))
    except Exception:
        return _json(start_response, "400 Bad Request", {"ok": False, "error": "invalid json"})

    install_id = str(data.get("install_id", "")).strip().lower()
    if not INSTALL_ID_RE.match(install_id):
        return _json(start_response, "400 Bad Request", {"ok": False, "error": "bad install_id"})
    if not _rate_ok(f"ping:{install_id}", limit=30, window_sec=3600):
        return _json(start_response, "429 Too Many Requests", {"ok": False, "error": "rate limit"})

    app_ver = str(data.get("app_version", "")).strip()
    if not VERSION_RE.match(app_ver):
        app_ver = "unknown"
    routing = str(data.get("routing_mode", "smart")).strip()
    if routing not in ALLOWED_ROUTING:
        routing = "smart"
    flt = str(data.get("filter_mode", "blacklist")).strip()
    if flt not in ALLOWED_FILTER:
        flt = "blacklist"
    dpi_preset = str(data.get("dpi_preset", "")).strip()
    if dpi_preset not in ALLOWED_PRESETS:
        dpi_preset = "custom"

    android_rel = re.sub(r"[^0-9A-Za-z._-]", "", str(data.get("android_rel", "")).strip())[:16]
    device = re.sub(r"[^0-9A-Za-z._+\-/ ]", "", str(data.get("device", "")).strip())[:48].strip()
    lang = re.sub(r"[^A-Za-z\-]", "", str(data.get("lang", "")).strip().lower())[:8]

    now = int(time.time())
    with _connect() as conn:
        conn.execute(
            """
            INSERT INTO users (
                install_id, app_version, android_sdk, android_rel, device, lang,
                routing_mode, filter_mode,
                enable_awg, awg_auto, enable_doh, enable_dpi, enable_tgws,
                dpi_preset, bl_apps_cnt, wl_apps_cnt, ai_apps_cnt, first_seen, last_seen
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(install_id) DO UPDATE SET
                app_version=excluded.app_version,
                android_sdk=excluded.android_sdk,
                android_rel=excluded.android_rel,
                device=excluded.device,
                lang=excluded.lang,
                routing_mode=excluded.routing_mode,
                filter_mode=excluded.filter_mode,
                enable_awg=excluded.enable_awg,
                awg_auto=excluded.awg_auto,
                enable_doh=excluded.enable_doh,
                enable_dpi=excluded.enable_dpi,
                enable_tgws=excluded.enable_tgws,
                dpi_preset=excluded.dpi_preset,
                bl_apps_cnt=excluded.bl_apps_cnt,
                wl_apps_cnt=excluded.wl_apps_cnt,
                ai_apps_cnt=excluded.ai_apps_cnt,
                last_seen=excluded.last_seen
            """,
            (
                install_id,
                app_ver,
                _clamp_int(data.get("android_sdk"), 0, 99),
                android_rel,
                device,
                lang,
                routing,
                flt,
                1 if data.get("enable_awg") else 0,
                1 if data.get("awg_auto") else 0,
                1 if data.get("enable_doh") else 0,
                1 if data.get("enable_dpi") else 0,
                1 if data.get("enable_tgws") else 0,
                dpi_preset,
                _clamp_int(data.get("bl_apps_cnt"), 0, 2000),
                _clamp_int(data.get("wl_apps_cnt"), 0, 2000),
                _clamp_int(data.get("ai_apps_cnt"), 0, 2000),
                now,
                now,
            ),
        )
    return _json(start_response, "200 OK", {"ok": True})


def _handle_feedback(environ: dict, start_response):
    body = _read_body(environ)
    if not body:
        return _json(start_response, "400 Bad Request", {"ok": False, "error": "empty body"})
    try:
        data = json.loads(body.decode("utf-8"))
    except Exception:
        return _json(start_response, "400 Bad Request", {"ok": False, "error": "invalid json"})

    install_id = str(data.get("install_id", "")).strip().lower()
    if not INSTALL_ID_RE.match(install_id):
        install_id = "anon"
    if not _rate_ok(f"fb:{install_id}", limit=10, window_sec=3600):
        return _json(start_response, "429 Too Many Requests", {"ok": False, "error": "rate limit"})

    message = str(data.get("message", "")).strip()
    if len(message) < 3:
        return _json(start_response, "400 Bad Request", {"ok": False, "error": "message too short"})
    message = message[:2000]

    kind = str(data.get("kind", "review")).strip().lower()
    if kind not in ALLOWED_KINDS:
        kind = "review"
    rating = _clamp_int(data.get("rating"), 0, 5, 0)
    app_ver = str(data.get("app_version", "")).strip()
    if not VERSION_RE.match(app_ver):
        app_ver = "unknown"

    with _connect() as conn:
        cur = conn.execute(
            "INSERT INTO feedback (install_id, app_version, kind, rating, message, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            (install_id, app_ver, kind, rating, message, int(time.time())),
        )
        fid = cur.lastrowid
    return _json(start_response, "200 OK", {"ok": True, "id": fid})


_BASE_CSS = """
:root{--bg:#121615;--card:#1a201f;--el:#212927;--bd:#2a3331;--ac:#78c6be;--ok:#66bb6a;--er:#e57373;--tx:#e8eeec;--mu:#95a3a0}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--tx);font:14px/1.45 -apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;padding:20px}
.wrap{max-width:1040px;margin:0 auto}
.top{display:flex;justify-content:space-between;align-items:center;gap:12px;margin-bottom:18px;flex-wrap:wrap}
h1{font-size:20px;margin:0;letter-spacing:-.2px}
h2{font-size:13px;text-transform:uppercase;letter-spacing:.6px;color:var(--mu);margin:0 0 12px}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:12px;margin-bottom:16px}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(290px,1fr));gap:12px;margin-bottom:16px}
.card{background:var(--card);border:1px solid var(--bd);border-radius:14px;padding:16px}
.kpi .val{font-size:28px;font-weight:700;color:var(--ac);line-height:1.1}
.kpi .lbl{font-size:12px;color:var(--mu);margin-top:4px}
.bar-row{display:flex;align-items:center;gap:10px;margin:7px 0;font-size:13px}
.bar-row .k{width:110px;color:var(--tx);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.bar-row .track{flex:1;height:8px;background:var(--bg);border-radius:99px;overflow:hidden;border:1px solid var(--bd)}
.bar-row .fill{height:100%;background:var(--ac);border-radius:99px}
.bar-row .v{width:46px;text-align:right;color:var(--mu);font-variant-numeric:tabular-nums}
.btn{background:var(--el);color:var(--tx);border:1px solid var(--bd);border-radius:10px;padding:7px 13px;cursor:pointer;font-size:13px;text-decoration:none;display:inline-block}
.btn:hover{border-color:var(--ac)}
.btn-ac{background:var(--ac);color:#0d1b1a;border-color:var(--ac);font-weight:600}
.btn-del{color:var(--er)}
.tabs{display:flex;gap:8px;flex-wrap:wrap;margin-bottom:12px}
.tabs a.active{background:#1e3835;border-color:var(--ac);color:var(--ac)}
.fb{border-top:1px solid var(--bd);padding:12px 0}
.fb:first-child{border-top:0;padding-top:0}
.fb.unread{border-left:3px solid var(--ac);padding-left:12px}
.fb-meta{display:flex;gap:10px;flex-wrap:wrap;align-items:center;color:var(--mu);font-size:12px;margin-bottom:6px}
.badge{padding:2px 8px;border-radius:99px;background:#1e3835;color:var(--ac);font-size:11px;font-weight:600}
.badge.bug{background:#3a1f1f;color:var(--er)}
.badge.idea{background:#1f3320;color:var(--ok)}
.fb-msg{white-space:pre-wrap;word-break:break-word;margin:0 0 8px}
.fb-acts{display:flex;gap:8px}
.login{max-width:340px;margin:14vh auto;background:var(--card);border:1px solid var(--bd);border-radius:16px;padding:24px}
input[type=password]{width:100%;background:var(--bg);color:var(--tx);border:1px solid var(--bd);border-radius:10px;padding:10px 12px;font-size:14px;margin:12px 0}
input[type=password]:focus{outline:none;border-color:var(--ac)}
.err{color:var(--er);font-size:13px;margin-bottom:8px}
.mu{color:var(--mu);font-size:12px}
"""


def _render_login(error: str = "") -> bytes:
    err_html = f'<div class="err">{html.escape(error)}</div>' if error else ""
    doc = f"""<!doctype html><html lang="ru"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Bypass Tunnel — Admin</title><style>{_BASE_CSS}</style></head><body>
<form class="login" method="post" action="/admin/login">
<h1>Bypass Tunnel</h1><div class="mu">Анонимная статистика и отзывы</div>
{err_html}
<input type="password" name="password" placeholder="Пароль администратора" autofocus required>
<button class="btn btn-ac" style="width:100%" type="submit">Войти</button>
</form></body></html>"""
    return doc.encode("utf-8")


def _bar_list(rows: list[tuple[str, int]], total: int) -> str:
    if not rows:
        return '<div class="mu">Нет данных</div>'
    denom = max(total, 1)
    out = []
    for k, v in rows:
        pct = min(100, round(v * 100 / denom))
        out.append(
            f'<div class="bar-row"><div class="k">{html.escape(str(k))}</div>'
            f'<div class="track"><div class="fill" style="width:{pct}%"></div></div>'
            f'<div class="v">{v}</div></div>'
        )
    return "".join(out)


def _fmt_ts(ts: int) -> str:
    return time.strftime("%d.%m.%Y %H:%M", time.localtime(ts))


def _render_dashboard(flt: str) -> bytes:
    now = int(time.time())
    with _connect() as conn:
        total = conn.execute("SELECT COUNT(*) FROM users").fetchone()[0]
        dau = conn.execute("SELECT COUNT(*) FROM users WHERE last_seen >= ?", (now - 86400,)).fetchone()[0]
        wau = conn.execute("SELECT COUNT(*) FROM users WHERE last_seen >= ?", (now - 7 * 86400,)).fetchone()[0]
        unread = conn.execute("SELECT COUNT(*) FROM feedback WHERE is_read = 0").fetchone()[0]

        versions = [(r[0] or "?", r[1]) for r in conn.execute(
            "SELECT app_version, COUNT(*) c FROM users GROUP BY app_version ORDER BY c DESC LIMIT 10"
        ).fetchall()]
        routing = [(r[0] or "?", r[1]) for r in conn.execute(
            "SELECT routing_mode, COUNT(*) c FROM users GROUP BY routing_mode ORDER BY c DESC"
        ).fetchall()]
        filters = [(r[0] or "?", r[1]) for r in conn.execute(
            "SELECT filter_mode, COUNT(*) c FROM users GROUP BY filter_mode ORDER BY c DESC"
        ).fetchall()]
        presets = [(r[0] or "—", r[1]) for r in conn.execute(
            "SELECT dpi_preset, COUNT(*) c FROM users WHERE enable_dpi = 1 GROUP BY dpi_preset ORDER BY c DESC LIMIT 10"
        ).fetchall()]
        mods = conn.execute(
            """
            SELECT
                COALESCE(SUM(enable_awg),0),
                COALESCE(SUM(awg_auto),0),
                COALESCE(SUM(enable_doh),0),
                COALESCE(SUM(enable_dpi),0),
                COALESCE(SUM(enable_tgws),0)
            FROM users
            """
        ).fetchone()
        mod_rows = [
            ("AmneziaWG", mods[0]),
            ("AWG Автовыбор", mods[1]),
            ("DoH DNS", mods[2]),
            ("ciadpi (DPI)", mods[3]),
            ("tg-ws-proxy", mods[4]),
        ]

        os_rows = [(r[0] or "?", r[1]) for r in conn.execute(
            """
            SELECT CASE
                WHEN android_rel != '' THEN 'Android ' || android_rel
                WHEN android_sdk > 0 THEN 'API ' || android_sdk
                ELSE '?'
            END AS os_label, COUNT(*) c
            FROM users GROUP BY os_label ORDER BY c DESC LIMIT 10
            """
        ).fetchall()]
        dev_rows = [(r[0] or "?", r[1]) for r in conn.execute(
            "SELECT device, COUNT(*) c FROM users WHERE device != '' GROUP BY device ORDER BY c DESC LIMIT 10"
        ).fetchall()]

        q = """
            SELECT f.*, u.device AS u_device, u.android_rel AS u_rel, u.lang AS u_lang
            FROM feedback f
            LEFT JOIN users u ON u.install_id = f.install_id
        """
        params: list = []
        if flt == "unread":
            q += " WHERE f.is_read = 0"
        elif flt in ALLOWED_KINDS:
            q += " WHERE f.kind = ?"
            params.append(flt)
        q += " ORDER BY f.created_at DESC LIMIT 150"
        fbs = conn.execute(q, params).fetchall()

    fb_html = []
    for r in fbs:
        cls = "fb unread" if not r["is_read"] else "fb"
        kind = r["kind"]
        badge_cls = f"badge {kind}" if kind in ("bug", "idea") else "badge"
        kind_lbl = {"bug": "баг", "idea": "идея", "review": "отзыв"}.get(kind, kind)
        stars = ("★" * r["rating"] + "☆" * (5 - r["rating"])) if r["rating"] > 0 else ""
        dev_info = " · ".join(p for p in (
            r["u_device"] or "",
            f'Android {r["u_rel"]}' if r["u_rel"] else "",
            r["u_lang"] or "",
        ) if p)
        dev_span = f'<span>{html.escape(dev_info)}</span>' if dev_info else ""
        read_btn = (
            f'<form method="post" action="/admin/feedback/{r["id"]}/read">'
            f'<button class="btn" type="submit">Прочитано</button></form>'
            if not r["is_read"] else ""
        )
        fb_html.append(
            f'<div class="{cls}">'
            f'<div class="fb-meta">'
            f'<span class="{badge_cls}">{html.escape(kind_lbl)}</span>'
            f'<span>{html.escape(stars)}</span>'
            f'<span>v{html.escape(r["app_version"])}</span>'
            f'{dev_span}'
            f'<span>{_fmt_ts(r["created_at"])}</span>'
            f'<span>{html.escape(r["install_id"][:8])}</span>'
            f'</div>'
            f'<p class="fb-msg">{html.escape(r["message"])}</p>'
            f'<div class="fb-acts">{read_btn}'
            f'<form method="post" action="/admin/feedback/{r["id"]}/delete" onsubmit="return confirm(\'Удалить?\')">'
            f'<button class="btn btn-del" type="submit">Удалить</button></form>'
            f'</div></div>'
        )
    if not fb_html:
        fb_html.append('<div class="mu">Отзывов пока нет</div>')

    def tab(name: str, label: str) -> str:
        act = "active" if flt == name else ""
        return f'<a class="btn {act}" href="/admin?filter={name}">{label}</a>'

    doc = f"""<!doctype html><html lang="ru"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Bypass Tunnel — Admin</title><style>{_BASE_CSS}</style></head><body><div class="wrap">
<div class="top">
  <div><h1>Bypass Tunnel</h1><div class="mu">Анонимная статистика (без IP, доменов, ключей и PII)</div></div>
  <div style="display:flex;gap:8px">
    <a class="btn" href="/admin?filter={html.escape(flt)}">Обновить</a>
    <form method="post" action="/admin/logout"><button class="btn" type="submit">Выйти</button></form>
  </div>
</div>
<div class="grid">
  <div class="card kpi"><div class="val">{total}</div><div class="lbl">Всего установок</div></div>
  <div class="card kpi"><div class="val">{dau}</div><div class="lbl">Активны 24ч</div></div>
  <div class="card kpi"><div class="val">{wau}</div><div class="lbl">Активны 7д</div></div>
  <div class="card kpi"><div class="val">{unread}</div><div class="lbl">Новых отзывов</div></div>
</div>
<div class="grid2">
  <div class="card"><h2>Модули</h2>{_bar_list(mod_rows, total)}</div>
  <div class="card"><h2>Версии</h2>{_bar_list(versions, total)}</div>
  <div class="card"><h2>ОС (Android)</h2>{_bar_list(os_rows, total)}</div>
  <div class="card"><h2>Устройства</h2>{_bar_list(dev_rows, total)}</div>
  <div class="card"><h2>Режим маршрутизации</h2>{_bar_list(routing, total)}</div>
  <div class="card"><h2>Списки (Ч/Б) и DPI пресеты</h2>{_bar_list(filters, total)}<div style="height:10px"></div>{_bar_list(presets, mods[3] or 1)}</div>
</div>
<div class="card">
  <h2>Отзывы и идеи</h2>
  <div class="tabs">
    {tab("all", "Все")}
    {tab("unread", f"Новые ({unread})")}
    {tab("bug", "Баги")}
    {tab("idea", "Идеи")}
    {tab("review", "Отзывы")}
  </div>
  {"".join(fb_html)}
</div>
</div></body></html>"""
    return doc.encode("utf-8")


def application(environ, start_response):
    _ensure_db()
    path = environ.get("PATH_INFO", "/") or "/"
    method = environ.get("REQUEST_METHOD", "GET").upper()

    if path == "/api/health" and method == "GET":
        return _json(start_response, "200 OK", {"ok": True})
    if path == "/api/ping" and method == "POST":
        return _handle_ping(environ, start_response)
    if path == "/api/feedback" and method == "POST":
        return _handle_feedback(environ, start_response)

    if path == "/admin/login" and method == "POST":
        if not _rate_ok("login:global", limit=15, window_sec=300):
            return _resp(start_response, "429 Too Many Requests", _render_login("Слишком много попыток, подожди 5 мин"), "text/html; charset=utf-8")
        form = parse_qs(_read_body(environ).decode("utf-8", "ignore"))
        pw = (form.get("password") or [""])[0]
        if not _verify_password(pw):
            return _resp(start_response, "401 Unauthorized", _render_login("Неверный пароль"), "text/html; charset=utf-8")
        token = secrets.token_urlsafe(32)
        now = int(time.time())
        with _connect() as conn:
            conn.execute("DELETE FROM sessions WHERE expires_at < ?", (now,))
            conn.execute(
                "INSERT INTO sessions (token_hash, created_at, expires_at) VALUES (?, ?, ?)",
                (_hash_token(token), now, now + SESSION_TTL),
            )
        cookie = f"{SESSION_COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={SESSION_TTL}"
        return _redirect(start_response, "/admin", [("Set-Cookie", cookie)])

    if path == "/admin/logout" and method == "POST":
        token = _get_cookie(environ, SESSION_COOKIE)
        if token:
            with _connect() as conn:
                conn.execute("DELETE FROM sessions WHERE token_hash = ?", (_hash_token(token),))
        cookie = f"{SESSION_COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0"
        return _redirect(start_response, "/admin", [("Set-Cookie", cookie)])

    m_read = re.match(r"^/admin/feedback/(\d+)/read$", path)
    if m_read and method == "POST":
        if not _is_authenticated(environ):
            return _redirect(start_response, "/admin")
        with _connect() as conn:
            conn.execute("UPDATE feedback SET is_read = 1 WHERE id = ?", (int(m_read.group(1)),))
        return _redirect(start_response, "/admin")

    m_del = re.match(r"^/admin/feedback/(\d+)/delete$", path)
    if m_del and method == "POST":
        if not _is_authenticated(environ):
            return _redirect(start_response, "/admin")
        with _connect() as conn:
            conn.execute("DELETE FROM feedback WHERE id = ?", (int(m_del.group(1)),))
        return _redirect(start_response, "/admin")

    if path in ("/", "/admin") and method == "GET":
        if not _is_authenticated(environ):
            return _resp(start_response, "200 OK", _render_login(), "text/html; charset=utf-8")
        qs = parse_qs(environ.get("QUERY_STRING", ""))
        flt = (qs.get("filter") or ["all"])[0]
        return _resp(start_response, "200 OK", _render_dashboard(flt), "text/html; charset=utf-8")

    return _json(start_response, "404 Not Found", {"ok": False, "error": "not found"})
