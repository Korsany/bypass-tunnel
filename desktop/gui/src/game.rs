//! Embedded HTML5/WASM Fruit Ninja served locally on demand (assets shared with Android).
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::OnceLock;

const INDEX_HTML: &[u8] = include_bytes!("../../../android/app/src/main/assets/game/index.html");
const MQ_JS: &[u8] = include_bytes!("../../../android/app/src/main/assets/game/mq_js_bundle.js");
const PLUGIN_JS: &[u8] = include_bytes!("../../../android/app/src/main/assets/game/plugin.js");
const WASM: &[u8] = include_bytes!("../../../android/app/src/main/assets/game/fruit_ninja.wasm");

static GAME_PORT: OnceLock<u16> = OnceLock::new();

fn handle_client(mut stream: TcpStream) {
    let mut buf = [0u8; 2048];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let req = String::from_utf8_lossy(&buf[..n]);
    let path = req
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/");

    let (status, mime, body): (&str, &str, &[u8]) = match path {
        "/" | "/index.html" => ("200 OK", "text/html; charset=utf-8", INDEX_HTML),
        "/mq_js_bundle.js" => ("200 OK", "application/javascript; charset=utf-8", MQ_JS),
        "/plugin.js" => ("200 OK", "application/javascript; charset=utf-8", PLUGIN_JS),
        "/fruit_ninja.wasm" => ("200 OK", "application/wasm", WASM),
        _ => ("404 Not Found", "text/plain; charset=utf-8", b"not found"),
    };

    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn ensure_server() -> Result<u16, String> {
    if let Some(&port) = GAME_PORT.get() {
        return Ok(port);
    }
    let listener = TcpListener::bind("127.0.0.1:47821")
        .or_else(|_| TcpListener::bind("127.0.0.1:0"))
        .map_err(|e| format!("Не удалось запустить сервер игры: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .port();
    let _ = GAME_PORT.set(port);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            std::thread::spawn(move || handle_client(conn));
        }
    });
    Ok(port)
}

pub fn game_url() -> Result<String, String> {
    let port = ensure_server()?;
    Ok(format!("http://127.0.0.1:{port}/"))
}

pub fn launch_fruit_ninja() -> Result<String, String> {
    let url = game_url()?;
    crate::system::open_url(&url);
    Ok("Fruit Ninja открыт во вкладке браузера (127.0.0.1)".into())
}
