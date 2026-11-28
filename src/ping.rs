//! Native Minecraft Server List Ping (SLP) client over raw TCP.
//!
//! Implements the modern 1.7+ VarInt-framed Handshake (`0x00`) + Status Request
//! (`0x00`) + Status Response (`0x00`) + Ping/Pong (`0x01`) exchange with zero
//! external dependencies.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

const PROTOCOL_VERSION: i32 = 767; // 1.21.1; servers accept any modern protocol for SLP status

#[derive(Clone, Debug, Serialize)]
pub struct ServerStatus {
    pub host: String,
    pub port: u16,
    pub version_name: String,
    pub protocol: i64,
    pub players_online: i64,
    pub players_max: i64,
    pub sample_players: Vec<String>,
    pub motd: String,
    pub latency_ms: u64,
}

/// Ping a Minecraft Java Edition server (`host` or `host:port` or `[v6]:port`).
pub fn ping_server(address: &str, timeout: Duration) -> Result<ServerStatus, String> {
    let (host, port_opt) = crate::launcher::parse_server(address)?;
    let port = port_opt.unwrap_or(25565);

    let addrs: Vec<_> = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| format!("Cannot resolve {host}:{port}: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("No IP address found for {host}:{port}"));
    }

    let mut last_err = String::new();
    let mut stream_opt = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => {
                stream_opt = Some(stream);
                break;
            }
            Err(err) => last_err = err.to_string(),
        }
    }
    let mut stream =
        stream_opt.ok_or_else(|| format!("Cannot connect to {host}:{port}: {last_err}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    // Packet 1: Handshake (ID 0x00) -> Next state = 1 (Status)
    let mut handshake = Vec::with_capacity(host.len() + 16);
    write_varint(&mut handshake, 0x00);
    write_varint(&mut handshake, PROTOCOL_VERSION);
    write_mc_string(&mut handshake, &host);
    handshake.extend_from_slice(&port.to_be_bytes());
    write_varint(&mut handshake, 1);
    send_packet(&mut stream, &handshake)?;

    // Packet 2: Status Request (ID 0x00, empty payload)
    let req_started = Instant::now();
    send_packet(&mut stream, &[0x00])?;

    // Response 1: Status Response (ID 0x00, JSON string)
    let (packet_id, body) = read_packet(&mut stream)?;
    let status_elapsed = req_started.elapsed();
    if packet_id != 0x00 {
        return Err(format!("Unexpected status packet ID: 0x{packet_id:02x}"));
    }
    let (json_text, _) = read_mc_string(&body)?;
    let value: serde_json::Value =
        serde_json::from_str(&json_text).map_err(|e| format!("Invalid server status JSON: {e}"))?;

    // Packet 3: Optional Ping/Pong (ID 0x01) for accurate RTT.
    let ping_token = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let mut ping_pkt = Vec::with_capacity(9);
    write_varint(&mut ping_pkt, 0x01);
    ping_pkt.extend_from_slice(&ping_token.to_be_bytes());
    let ping_started = Instant::now();
    let latency_ms = if send_packet(&mut stream, &ping_pkt).is_ok()
        && matches!(read_packet(&mut stream), Ok((0x01, _)))
    {
        ping_started.elapsed().as_millis() as u64
    } else {
        status_elapsed.as_millis() as u64
    };

    let version_name = value["version"]["name"]
        .as_str()
        .unwrap_or("unknown")
        .to_string();
    let protocol = value["version"]["protocol"].as_i64().unwrap_or(0);
    let players_online = value["players"]["online"].as_i64().unwrap_or(0);
    let players_max = value["players"]["max"].as_i64().unwrap_or(0);
    let sample_players = value["players"]["sample"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p["name"].as_str().map(strip_mc_formatting))
                .filter(|name| !name.is_empty())
                .take(12)
                .collect()
        })
        .unwrap_or_default();
    let motd = extract_motd(&value["description"]);

    Ok(ServerStatus {
        host,
        port,
        version_name: strip_mc_formatting(&version_name),
        protocol,
        players_online,
        players_max,
        sample_players,
        motd,
        latency_ms,
    })
}

fn send_packet(stream: &mut impl Write, payload: &[u8]) -> Result<(), String> {
    let mut framed = Vec::with_capacity(payload.len() + 5);
    write_varint(&mut framed, payload.len() as i32);
    framed.extend_from_slice(payload);
    stream
        .write_all(&framed)
        .map_err(|e| format!("Failed to send packet: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("Failed to flush packet: {e}"))
}

fn read_packet(stream: &mut impl Read) -> Result<(i32, Vec<u8>), String> {
    let length = read_varint_stream(stream)?;
    if !(1..=2_097_152).contains(&length) {
        return Err(format!("Invalid server packet length: {length}"));
    }
    let mut buf = vec![0u8; length as usize];
    stream
        .read_exact(&mut buf)
        .map_err(|e| format!("Truncated server response: {e}"))?;
    let (id, consumed) = read_varint_slice(&buf)?;
    Ok((id, buf[consumed..].to_vec()))
}

fn write_varint(out: &mut Vec<u8>, mut value: i32) {
    let mut u = value as u32;
    loop {
        if (u & !0x7F) == 0 {
            out.push(u as u8);
            break;
        }
        out.push(((u & 0x7F) | 0x80) as u8);
        u >>= 7;
        let _ = &mut value;
    }
}

fn read_varint_stream(stream: &mut impl Read) -> Result<i32, String> {
    let mut result = 0u32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let mut byte = [0u8; 1];
        stream
            .read_exact(&mut byte)
            .map_err(|e| format!("Failed to read VarInt: {e}"))?;
        result |= u32::from(byte[0] & 0x7F) << shift;
        if (byte[0] & 0x80) == 0 {
            return Ok(result as i32);
        }
        shift += 7;
    }
    Err("VarInt too long".into())
}

fn read_varint_slice(buf: &[u8]) -> Result<(i32, usize), String> {
    let mut result = 0u32;
    let mut shift = 0u32;
    for (index, &byte) in buf.iter().take(5).enumerate() {
        result |= u32::from(byte & 0x7F) << shift;
        if (byte & 0x80) == 0 {
            return Ok((result as i32, index + 1));
        }
        shift += 7;
    }
    Err("VarInt too long".into())
}

fn write_mc_string(out: &mut Vec<u8>, text: &str) {
    write_varint(out, text.len() as i32);
    out.extend_from_slice(text.as_bytes());
}

fn read_mc_string(buf: &[u8]) -> Result<(String, usize), String> {
    let (len, used) = read_varint_slice(buf)?;
    if len < 0 || used + (len as usize) > buf.len() {
        return Err("Invalid Minecraft string length".into());
    }
    let slice = &buf[used..used + len as usize];
    let text = String::from_utf8_lossy(slice).to_string();
    Ok((text, used + len as usize))
}

/// Flatten Minecraft's JSON chat component tree into clean plain text.
pub fn extract_motd(value: &serde_json::Value) -> String {
    let mut out = String::new();
    collect_chat_text(value, &mut out);
    let cleaned = strip_mc_formatting(&out);
    cleaned
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" / ")
}

fn collect_chat_text(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::String(text) => out.push_str(text),
        serde_json::Value::Array(items) => {
            for item in items {
                collect_chat_text(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(|v| v.as_str()) {
                out.push_str(text);
            }
            if let Some(extra) = map.get("extra") {
                collect_chat_text(extra, out);
            }
        }
        _ => {}
    }
}

/// Remove Minecraft legacy `§a`..`§r` formatting codes.
pub fn strip_mc_formatting(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '§' {
            let _ = chars.next();
            continue;
        }
        if !ch.is_control() || ch == '\n' {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn motd_flattens_components_and_strips_color_codes() {
        let desc = serde_json::json!({
            "text": "§aWelcome ",
            "extra": [
                {"text": "§bto §lHot-RS"},
                {"text": "\n§7Survival Server"}
            ]
        });
        assert_eq!(extract_motd(&desc), "Welcome to Hot-RS / Survival Server");
    }

    #[test]
    fn varint_round_trips() {
        for value in [0, 1, 127, 128, 25565, 2_097_151] {
            let mut buf = Vec::new();
            write_varint(&mut buf, value);
            let (decoded, used) = read_varint_slice(&buf).unwrap();
            assert_eq!(decoded, value);
            assert_eq!(used, buf.len());
        }
    }

    #[test]
    fn pings_a_mock_slp_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let (hs_id, _) = read_packet(&mut stream).unwrap();
            assert_eq!(hs_id, 0x00);
            let (req_id, _) = read_packet(&mut stream).unwrap();
            assert_eq!(req_id, 0x00);

            let status_json = serde_json::json!({
                "version": {"name": "Paper 1.21.4", "protocol": 769},
                "players": {"max": 100, "online": 7, "sample": [{"name": "Steve", "id": "1"}]},
                "description": {"text": "§6Test §aMinecraft §fServer"}
            })
            .to_string();
            let mut resp = Vec::new();
            write_varint(&mut resp, 0x00);
            write_mc_string(&mut resp, &status_json);
            send_packet(&mut stream, &resp).unwrap();

            let (ping_id, ping_body) = read_packet(&mut stream).unwrap();
            assert_eq!(ping_id, 0x01);
            let mut pong = Vec::new();
            write_varint(&mut pong, 0x01);
            pong.extend_from_slice(&ping_body);
            send_packet(&mut stream, &pong).unwrap();
        });

        let status = ping_server(&format!("127.0.0.1:{port}"), Duration::from_secs(3)).unwrap();
        handle.join().unwrap();
        assert_eq!(status.version_name, "Paper 1.21.4");
        assert_eq!(status.protocol, 769);
        assert_eq!(status.players_online, 7);
        assert_eq!(status.players_max, 100);
        assert_eq!(status.sample_players, vec!["Steve"]);
        assert_eq!(status.motd, "Test Minecraft Server");
    }
}
