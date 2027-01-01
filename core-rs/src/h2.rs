//! Minimal pure-Rust synchronous HTTP/2 (single active stream per conn, keep-alive pooled)
//! client over rustls. Exists so DoH endpoints that require HTTP/2 (e.g. dns.nullsproxy.com,
//! dns.malw.link) work directly and reuse TLS+H2 connections without tokio/h2/reqwest.

use crate::http::{HttpResponse, ParsedUrl};
use rustls::{ClientConnection, StreamOwned};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const CLIENT_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

const FRAME_DATA: u8 = 0x0;
const FRAME_HEADERS: u8 = 0x1;
const FRAME_RST_STREAM: u8 = 0x3;
const FRAME_SETTINGS: u8 = 0x4;
const FRAME_PING: u8 = 0x6;
const FRAME_GOAWAY: u8 = 0x7;
const FRAME_WINDOW_UPDATE: u8 = 0x8;
const FRAME_CONTINUATION: u8 = 0x9;

const FLAG_END_STREAM: u8 = 0x1;
const FLAG_ACK: u8 = 0x1;
const FLAG_END_HEADERS: u8 = 0x4;
const FLAG_PADDED: u8 = 0x8;
const FLAG_PRIORITY: u8 = 0x20;

const INIT_WINDOW: u32 = 1024 * 1024;
const MAX_DATA_CHUNK: usize = 16384;
const MAX_HEADER_BLOCK: usize = 128 * 1024;

// RFC 7541 Appendix A static table (1-indexed; index 0 unused).
const STATIC_TABLE: &[(&str, &str)] = &[
    ("", ""),
    (":authority", ""),
    (":method", "GET"),
    (":method", "POST"),
    (":path", "/"),
    (":path", "/index.html"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "200"),
    (":status", "204"),
    (":status", "206"),
    (":status", "304"),
    (":status", "400"),
    (":status", "404"),
    (":status", "500"),
    ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"),
    ("accept-language", ""),
    ("accept-ranges", ""),
    ("accept", ""),
    ("access-control-allow-origin", ""),
    ("age", ""),
    ("allow", ""),
    ("authorization", ""),
    ("cache-control", ""),
    ("content-disposition", ""),
    ("content-encoding", ""),
    ("content-language", ""),
    ("content-length", ""),
    ("content-location", ""),
    ("content-range", ""),
    ("content-type", ""),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("expect", ""),
    ("expires", ""),
    ("from", ""),
    ("host", ""),
    ("if-match", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("if-range", ""),
    ("if-unmodified-since", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("max-forwards", ""),
    ("proxy-authenticate", ""),
    ("proxy-authorization", ""),
    ("range", ""),
    ("referer", ""),
    ("refresh", ""),
    ("retry-after", ""),
    ("server", ""),
    ("set-cookie", ""),
    ("strict-transport-security", ""),
    ("transfer-encoding", ""),
    ("user-agent", ""),
    ("vary", ""),
    ("via", ""),
    ("www-authenticate", ""),
];

fn rem_timeout(deadline: Option<Instant>) -> Result<Option<Duration>, String> {
    let Some(dl) = deadline else {
        return Ok(None);
    };
    let rem = dl.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return Err("HTTP/2 timeout".into());
    }
    Ok(Some(rem))
}

fn set_timeouts(tls: &mut StreamOwned<ClientConnection, TcpStream>, deadline: Option<Instant>) -> Result<(), String> {
    let rem = rem_timeout(deadline)?;
    let sock = tls.get_mut();
    sock.set_read_timeout(rem).map_err(|e| format!("h2 set_read_timeout: {e}"))?;
    sock.set_write_timeout(rem).map_err(|e| format!("h2 set_write_timeout: {e}"))?;
    Ok(())
}

fn read_exact_dl(
    tls: &mut StreamOwned<ClientConnection, TcpStream>,
    buf: &mut [u8],
    deadline: Option<Instant>,
) -> Result<(), String> {
    let mut off = 0usize;
    while off < buf.len() {
        set_timeouts(tls, deadline)?;
        match tls.read(&mut buf[off..]) {
            Ok(0) => return Err("HTTP/2 unexpected EOF".into()),
            Ok(n) => off += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("HTTP/2 read: {e}")),
        }
    }
    Ok(())
}

fn write_all_dl(
    tls: &mut StreamOwned<ClientConnection, TcpStream>,
    data: &[u8],
    deadline: Option<Instant>,
) -> Result<(), String> {
    let mut off = 0usize;
    while off < data.len() {
        set_timeouts(tls, deadline)?;
        match tls.write(&data[off..]) {
            Ok(0) => return Err("HTTP/2 write EOF".into()),
            Ok(n) => off += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("HTTP/2 write: {e}")),
        }
    }
    set_timeouts(tls, deadline)?;
    tls.flush().map_err(|e| format!("HTTP/2 flush: {e}"))?;
    Ok(())
}

fn write_frame(
    tls: &mut StreamOwned<ClientConnection, TcpStream>,
    ftype: u8,
    flags: u8,
    stream_id: u32,
    payload: &[u8],
    deadline: Option<Instant>,
) -> Result<(), String> {
    let len = payload.len();
    if len > 0x00FF_FFFF {
        return Err("HTTP/2 frame too large".into());
    }
    let mut hdr = [0u8; 9];
    hdr[0] = ((len >> 16) & 0xFF) as u8;
    hdr[1] = ((len >> 8) & 0xFF) as u8;
    hdr[2] = (len & 0xFF) as u8;
    hdr[3] = ftype;
    hdr[4] = flags;
    hdr[5..9].copy_from_slice(&(stream_id & 0x7FFF_FFFF).to_be_bytes());
    let mut buf = Vec::with_capacity(9 + len);
    buf.extend_from_slice(&hdr);
    buf.extend_from_slice(payload);
    write_all_dl(tls, &buf, deadline)
}

fn read_frame(
    tls: &mut StreamOwned<ClientConnection, TcpStream>,
    deadline: Option<Instant>,
) -> Result<(u8, u8, u32, Vec<u8>), String> {
    let mut hdr = [0u8; 9];
    read_exact_dl(tls, &mut hdr, deadline)?;
    let len = ((hdr[0] as usize) << 16) | ((hdr[1] as usize) << 8) | (hdr[2] as usize);
    if len > 256 * 1024 {
        return Err(format!("HTTP/2 oversized frame: {len}"));
    }
    let ftype = hdr[3];
    let flags = hdr[4];
    let stream_id = u32::from_be_bytes([hdr[5], hdr[6], hdr[7], hdr[8]]) & 0x7FFF_FFFF;
    let mut payload = vec![0u8; len];
    if len > 0 {
        read_exact_dl(tls, &mut payload, deadline)?;
    }
    Ok((ftype, flags, stream_id, payload))
}

fn hpack_encode_int(out: &mut Vec<u8>, prefix_bits: u8, prefix_mask: u8, mut val: usize) {
    let max_first = (1usize << prefix_bits) - 1;
    if val < max_first {
        out.push(prefix_mask | (val as u8));
    } else {
        out.push(prefix_mask | (max_first as u8));
        val -= max_first;
        while val >= 128 {
            out.push(((val & 0x7F) as u8) | 0x80);
            val >>= 7;
        }
        out.push(val as u8);
    }
}

fn hpack_encode_str(out: &mut Vec<u8>, s: &[u8]) {
    // Plain (non-Huffman) string literal.
    hpack_encode_int(out, 7, 0x00, s.len());
    out.extend_from_slice(s);
}

fn encode_req_headers(
    method: &str,
    parsed: &ParsedUrl,
    authority: &str,
    headers: &[(&str, &str)],
    body_len: usize,
    drop_content_headers: bool,
    strip_auth_headers: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    let push_lit = |buf: &mut Vec<u8>, name: &str, val: &str| {
        buf.push(0x00); // Literal Header Field without Indexing, new name
        hpack_encode_str(buf, name.as_bytes());
        hpack_encode_str(buf, val.as_bytes());
    };
    push_lit(&mut out, ":method", method);
    push_lit(&mut out, ":scheme", if parsed.https { "https" } else { "http" });
    push_lit(&mut out, ":authority", authority);
    push_lit(&mut out, ":path", &parsed.path);
    for (k, v) in headers {
        let lk = k.to_ascii_lowercase();
        if matches!(
            lk.as_str(),
            "connection" | "host" | "keep-alive" | "proxy-connection" | "transfer-encoding" | "upgrade" | "content-length"
        ) {
            continue;
        }
        if drop_content_headers && lk == "content-type" {
            continue;
        }
        if strip_auth_headers && (lk == "authorization" || lk == "cookie") {
            continue;
        }
        push_lit(&mut out, &lk, v);
    }
    if body_len > 0 {
        push_lit(&mut out, "content-length", &body_len.to_string());
    }
    out
}

fn hpack_decode_int(data: &[u8], pos: &mut usize, prefix_bits: u8) -> Result<usize, String> {
    if *pos >= data.len() {
        return Err("HPACK int EOF".into());
    }
    let max_first = (1usize << prefix_bits) - 1;
    let first = (data[*pos] as usize) & max_first;
    *pos += 1;
    if first < max_first {
        return Ok(first);
    }
    let mut val = first;
    let mut shift = 0u32;
    loop {
        if *pos >= data.len() {
            return Err("HPACK int truncated".into());
        }
        let b = data[*pos] as usize;
        *pos += 1;
        let add = (b & 0x7F)
            .checked_shl(shift)
            .ok_or_else(|| "HPACK int overflow".to_string())?;
        val = val
            .checked_add(add)
            .ok_or_else(|| "HPACK int overflow".to_string())?;
        if (b & 0x80) == 0 {
            return Ok(val);
        }
        shift += 7;
        if shift > 28 {
            return Err("HPACK int too large".into());
        }
    }
}

fn hpack_decode_str(data: &[u8], pos: &mut usize) -> Result<Option<String>, String> {
    if *pos >= data.len() {
        return Err("HPACK str EOF".into());
    }
    let huffman = (data[*pos] & 0x80) != 0;
    let len = hpack_decode_int(data, pos, 7)?;
    let end = pos
        .checked_add(len)
        .ok_or_else(|| "HPACK str overflow".to_string())?;
    if end > data.len() {
        return Err("HPACK str truncated".into());
    }
    let raw = &data[*pos..end];
    *pos = end;
    if huffman {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(raw).into_owned()))
}

fn decode_response_headers(block: &[u8], dyn_table: &mut Vec<(String, String)>) -> Result<(u16, Vec<(String, String)>), String> {
    let mut pos = 0usize;
    let mut status = 0u16;
    let mut headers = Vec::new();
    let static_len = STATIC_TABLE.len() - 1; // 61

    let lookup = |idx: usize, dt: &[(String, String)]| -> Option<(String, String)> {
        if idx == 0 {
            return None;
        }
        if idx <= static_len {
            let (k, v) = STATIC_TABLE[idx];
            Some((k.to_string(), v.to_string()))
        } else {
            let di = idx - static_len - 1;
            dt.get(di).cloned()
        }
    };

    while pos < block.len() {
        let b = block[pos];
        let (name_opt, val_opt, index_new) = if (b & 0x80) != 0 {
            let idx = hpack_decode_int(block, &mut pos, 7)?;
            match lookup(idx, dyn_table) {
                Some((k, v)) => (Some(k), Some(v), false),
                None => (None, None, false),
            }
        } else if (b & 0xC0) == 0x40 {
            let idx = hpack_decode_int(block, &mut pos, 6)?;
            let name = if idx == 0 {
                hpack_decode_str(block, &mut pos)?
            } else {
                lookup(idx, dyn_table).map(|(k, _)| k)
            };
            let val = hpack_decode_str(block, &mut pos)?;
            (name, val, true)
        } else if (b & 0xE0) == 0x20 {
            let new_size = hpack_decode_int(block, &mut pos, 5)?;
            if new_size == 0 {
                dyn_table.clear();
            }
            continue;
        } else {
            let idx = hpack_decode_int(block, &mut pos, 4)?;
            let name = if idx == 0 {
                hpack_decode_str(block, &mut pos)?
            } else {
                lookup(idx, dyn_table).map(|(k, _)| k)
            };
            let val = hpack_decode_str(block, &mut pos)?;
            (name, val, false)
        };

        if let (Some(k), Some(v)) = (name_opt.as_ref(), val_opt.as_ref()) {
            if k == ":status" {
                if let Ok(s) = v.parse::<u16>() {
                    status = s;
                }
            } else if !k.starts_with(':') {
                headers.push((k.clone(), v.clone()));
            }
        }
        if index_new {
            let k = name_opt.unwrap_or_default();
            let v = val_opt.unwrap_or_default();
            dyn_table.insert(0, (k, v));
            if dyn_table.len() > 256 {
                dyn_table.truncate(256);
            }
        }
    }
    Ok((status, headers))
}

/// Reusable single-active-stream HTTP/2 connection kept alive in `http.rs`.
pub(crate) struct H2Conn {
    tls: StreamOwned<ClientConnection, TcpStream>,
    next_stream_id: u32,
    dyn_table: Vec<(String, String)>,
    goaway: bool,
    pub(crate) last_used: Instant,
}

impl H2Conn {
    pub(crate) fn connect(
        mut tls: StreamOwned<ClientConnection, TcpStream>,
        deadline: Option<Instant>,
    ) -> Result<Self, String> {
        let mut settings_payload = [0u8; 12];
        settings_payload[0..2].copy_from_slice(&2u16.to_be_bytes()); // SETTINGS_ENABLE_PUSH = 0
        settings_payload[2..6].copy_from_slice(&0u32.to_be_bytes());
        settings_payload[6..8].copy_from_slice(&4u16.to_be_bytes()); // SETTINGS_INITIAL_WINDOW_SIZE = 1MB
        settings_payload[8..12].copy_from_slice(&INIT_WINDOW.to_be_bytes());

        let mut init_buf = Vec::with_capacity(CLIENT_PREFACE.len() + 9 + 12 + 9 + 4);
        init_buf.extend_from_slice(CLIENT_PREFACE);
        init_buf.extend_from_slice(&[0, 0, 12, FRAME_SETTINGS, 0, 0, 0, 0, 0]);
        init_buf.extend_from_slice(&settings_payload);
        init_buf.extend_from_slice(&[0, 0, 4, FRAME_WINDOW_UPDATE, 0, 0, 0, 0, 0]);
        init_buf.extend_from_slice(&INIT_WINDOW.to_be_bytes());
        write_all_dl(&mut tls, &init_buf, deadline)?;

        Ok(Self {
            tls,
            next_stream_id: 1,
            dyn_table: Vec::new(),
            goaway: false,
            last_used: Instant::now(),
        })
    }

    pub(crate) fn is_reusable(&self, max_idle: Duration) -> bool {
        !self.goaway
            && self.next_stream_id < 0x4000_0000
            && self.last_used.elapsed() < max_idle
    }

    pub(crate) fn request(
        &mut self,
        method: &str,
        parsed: &ParsedUrl,
        authority: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        max_body: usize,
        expect_body: bool,
        drop_content_headers: bool,
        strip_auth_headers: bool,
        deadline: Option<Instant>,
    ) -> Result<(HttpResponse, bool), String> {
        let my_stream = self.next_stream_id;
        self.next_stream_id = self.next_stream_id.saturating_add(2);

        let hdr_block = encode_req_headers(
            method,
            parsed,
            authority,
            headers,
            body.len(),
            drop_content_headers,
            strip_auth_headers,
        );
        let hdr_flags = FLAG_END_HEADERS | if body.is_empty() { FLAG_END_STREAM } else { 0 };
        write_frame(&mut self.tls, FRAME_HEADERS, hdr_flags, my_stream, &hdr_block, deadline)?;

        if !body.is_empty() {
            let mut off = 0usize;
            while off < body.len() {
                let end = (off + MAX_DATA_CHUNK).min(body.len());
                let flags = if end == body.len() { FLAG_END_STREAM } else { 0 };
                write_frame(&mut self.tls, FRAME_DATA, flags, my_stream, &body[off..end], deadline)?;
                off = end;
            }
        }

        let mut status = 0u16;
        let mut resp_headers: Vec<(String, String)> = Vec::new();
        let mut resp_body = Vec::new();
        let mut header_block = Vec::new();
        let mut in_headers = false;
        let mut headers_end_stream = false;
        let mut got_final_headers = false;
        let mut truncated = false;

        loop {
            let (ftype, flags, stream_id, payload) = read_frame(&mut self.tls, deadline)?;
            match ftype {
                FRAME_SETTINGS => {
                    if (flags & FLAG_ACK) == 0 {
                        write_frame(&mut self.tls, FRAME_SETTINGS, FLAG_ACK, 0, &[], deadline)?;
                    }
                }
                FRAME_PING => {
                    if (flags & FLAG_ACK) == 0 && payload.len() == 8 {
                        write_frame(&mut self.tls, FRAME_PING, FLAG_ACK, 0, &payload, deadline)?;
                    }
                }
                FRAME_WINDOW_UPDATE => {}
                FRAME_RST_STREAM if stream_id == my_stream => {
                    let code = if payload.len() >= 4 {
                        u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]])
                    } else {
                        0
                    };
                    return Err(format!("HTTP/2 RST_STREAM code={code}"));
                }
                FRAME_GOAWAY => {
                    self.goaway = true;
                    let last_id = if payload.len() >= 4 {
                        u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) & 0x7FFF_FFFF
                    } else {
                        0
                    };
                    if !got_final_headers && last_id < my_stream {
                        return Err("HTTP/2 GOAWAY before response".into());
                    }
                    if got_final_headers {
                        break;
                    }
                }
                FRAME_HEADERS if stream_id == my_stream => {
                    let mut slice = payload.as_slice();
                    let mut pad_len = 0usize;
                    if (flags & FLAG_PADDED) != 0 {
                        if slice.is_empty() {
                            return Err("HTTP/2 bad padded HEADERS".into());
                        }
                        pad_len = slice[0] as usize;
                        slice = &slice[1..];
                    }
                    if (flags & FLAG_PRIORITY) != 0 {
                        if slice.len() < 5 {
                            return Err("HTTP/2 short priority HEADERS".into());
                        }
                        slice = &slice[5..];
                    }
                    if pad_len > slice.len() {
                        return Err("HTTP/2 HEADERS pad overflow".into());
                    }
                    let frag = &slice[..slice.len() - pad_len];
                    header_block.clear();
                    header_block.extend_from_slice(frag);
                    headers_end_stream = (flags & FLAG_END_STREAM) != 0;
                    if (flags & FLAG_END_HEADERS) != 0 {
                        let (st, hdrs) = decode_response_headers(&header_block, &mut self.dyn_table)?;
                        header_block.clear();
                        if (100..=199).contains(&st) && st != 101 && !headers_end_stream {
                            continue;
                        }
                        status = st;
                        resp_headers = hdrs;
                        got_final_headers = true;
                        if headers_end_stream || !expect_body || status == 204 || status == 304 {
                            if !headers_end_stream && (!expect_body || status == 204 || status == 304) {
                                truncated = true;
                            }
                            break;
                        }
                    } else {
                        in_headers = true;
                    }
                }
                FRAME_CONTINUATION if stream_id == my_stream && in_headers => {
                    if header_block.len() + payload.len() > MAX_HEADER_BLOCK {
                        return Err("HTTP/2 header block too large".into());
                    }
                    header_block.extend_from_slice(&payload);
                    if (flags & FLAG_END_HEADERS) != 0 {
                        in_headers = false;
                        let (st, hdrs) = decode_response_headers(&header_block, &mut self.dyn_table)?;
                        header_block.clear();
                        if (100..=199).contains(&st) && st != 101 && !headers_end_stream {
                            continue;
                        }
                        status = st;
                        resp_headers = hdrs;
                        got_final_headers = true;
                        if headers_end_stream || !expect_body || status == 204 || status == 304 {
                            if !headers_end_stream && (!expect_body || status == 204 || status == 304) {
                                truncated = true;
                            }
                            break;
                        }
                    }
                }
                FRAME_DATA if stream_id == my_stream => {
                    let mut slice = payload.as_slice();
                    if (flags & FLAG_PADDED) != 0 {
                        if slice.is_empty() {
                            return Err("HTTP/2 bad padded DATA".into());
                        }
                        let pad = slice[0] as usize;
                        slice = &slice[1..];
                        if pad > slice.len() {
                            return Err("HTTP/2 DATA pad overflow".into());
                        }
                        slice = &slice[..slice.len() - pad];
                    }
                    let room = max_body.saturating_sub(resp_body.len());
                    if room > 0 && !slice.is_empty() {
                        let take = room.min(slice.len());
                        resp_body.extend_from_slice(&slice[..take]);
                    }
                    let end_stream = (flags & FLAG_END_STREAM) != 0;
                    if end_stream {
                        break;
                    }
                    if resp_body.len() >= max_body {
                        truncated = true;
                        break;
                    }
                    if !payload.is_empty() {
                        let inc = (payload.len() as u32).to_be_bytes();
                        let _ = write_frame(&mut self.tls, FRAME_WINDOW_UPDATE, 0, 0, &inc, deadline);
                        let _ = write_frame(&mut self.tls, FRAME_WINDOW_UPDATE, 0, my_stream, &inc, deadline);
                    }
                }
                // Ignore late frames from previous completed streams, keep decoding HPACK
                // headers if any came from a prior stream so dynamic table stays synced.
                FRAME_HEADERS if stream_id < my_stream && (flags & FLAG_END_HEADERS) != 0 => {
                    let mut slice = payload.as_slice();
                    let mut pad_len = 0usize;
                    if (flags & FLAG_PADDED) != 0 && !slice.is_empty() {
                        pad_len = slice[0] as usize;
                        slice = &slice[1..];
                    }
                    if (flags & FLAG_PRIORITY) != 0 && slice.len() >= 5 {
                        slice = &slice[5..];
                    }
                    if pad_len <= slice.len() {
                        let _ = decode_response_headers(&slice[..slice.len() - pad_len], &mut self.dyn_table);
                    }
                }
                _ => {}
            }
        }

        if status == 0 {
            return Err("HTTP/2 missing :status".into());
        }
        self.last_used = Instant::now();
        let can_reuse = !truncated && !self.goaway && self.next_stream_id < 0x4000_0000;
        Ok((
            HttpResponse {
                status,
                headers: resp_headers,
                body: resp_body,
            },
            can_reuse,
        ))
    }
}
