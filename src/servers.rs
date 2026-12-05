//! Saved Minecraft server bookmarks (`launcher_servers.json`), instance
//! `servers.dat` NBT reader, and concurrent SLP status probing.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::ping::{self, ServerStatus};
use crate::util;

pub const SERVERS_FILE: &str = "launcher_servers.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedServer {
    pub name: String,
    pub address: String,
    #[serde(default = "default_source")]
    pub source: String,
}

fn default_source() -> String {
    "launcher".into()
}

#[derive(Clone, Debug, Serialize)]
pub struct ServerPingEntry {
    pub name: String,
    pub address: String,
    pub source: String,
    pub status: Option<ServerStatus>,
    pub error: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct BookmarkFile {
    #[serde(default)]
    servers: Vec<BookmarkRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct BookmarkRecord {
    name: String,
    address: String,
}

pub fn bookmarks_path(game_dir: &Path) -> PathBuf {
    game_dir.join(SERVERS_FILE)
}

/// Load launcher-saved server bookmarks (`<game_dir>/launcher_servers.json`).
pub fn list_bookmarks(game_dir: &Path) -> Vec<SavedServer> {
    let path = bookmarks_path(game_dir);
    let Ok(bytes) = fs::read(&path) else {
        return Vec::new();
    };
    let Ok(file) = serde_json::from_slice::<BookmarkFile>(&bytes) else {
        return Vec::new();
    };
    file.servers
        .into_iter()
        .filter(|item| !item.address.trim().is_empty())
        .map(|item| SavedServer {
            name: if item.name.trim().is_empty() {
                item.address.clone()
            } else {
                item.name
            },
            address: item.address,
            source: "launcher".into(),
        })
        .collect()
}

/// Add or update a server bookmark after validating the address.
pub fn add_bookmark(game_dir: &Path, address: &str, name: Option<&str>) -> AppResult<SavedServer> {
    let addr = address.trim();
    crate::launcher::parse_server(addr).map_err(AppError::Generic)?;
    let label = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(addr)
        .to_string();

    let path = bookmarks_path(game_dir);
    let mut file = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<BookmarkFile>(&bytes).map_err(|error| {
            AppError::Generic(format!(
                "Cannot parse {}: {error} (refusing to overwrite)",
                path.display()
            ))
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => BookmarkFile::default(),
        Err(error) => return Err(error.into()),
    };

    if let Some(existing) = file
        .servers
        .iter_mut()
        .find(|item| item.address.eq_ignore_ascii_case(addr))
    {
        existing.name = label.clone();
        existing.address = addr.to_string();
    } else {
        file.servers.push(BookmarkRecord {
            name: label.clone(),
            address: addr.to_string(),
        });
    }
    fs::create_dir_all(game_dir)?;
    util::atomic_write(&path, &serde_json::to_vec_pretty(&file)?)?;
    Ok(SavedServer {
        name: label,
        address: addr.to_string(),
        source: "launcher".into(),
    })
}

/// Remove a bookmark matching either exact address or exact name (case-insensitive).
pub fn remove_bookmark(game_dir: &Path, query: &str) -> AppResult<Option<SavedServer>> {
    let target = query.trim();
    if target.is_empty() {
        return Err(AppError::Generic("Server name or address is empty".into()));
    }
    let path = bookmarks_path(game_dir);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut file: BookmarkFile = serde_json::from_slice(&bytes).map_err(|error| {
        AppError::Generic(format!(
            "Cannot parse {}: {error} (refusing to overwrite)",
            path.display()
        ))
    })?;
    let Some(pos) = file.servers.iter().position(|item| {
        item.address.eq_ignore_ascii_case(target) || item.name.eq_ignore_ascii_case(target)
    }) else {
        return Ok(None);
    };
    let removed = file.servers.remove(pos);
    util::atomic_write(&path, &serde_json::to_vec_pretty(&file)?)?;
    Ok(Some(SavedServer {
        name: removed.name,
        address: removed.address,
        source: "launcher".into(),
    }))
}

/// Merge launcher bookmarks, the instance's `instance.json` auto-join server,
/// and the instance's Minecraft `servers.dat` NBT list without duplicates.
pub fn list_all_servers(game_dir: &Path, instance: Option<&str>) -> Vec<SavedServer> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for server in list_bookmarks(game_dir) {
        if seen.insert(server.address.to_ascii_lowercase()) {
            out.push(server);
        }
    }

    if let Some(id) = instance.filter(|id| util::validate_component(id).is_ok()) {
        if let Some(marker) = crate::instance::marker_for(game_dir, id) {
            if let Some(addr) = marker.server.filter(|s| !s.trim().is_empty()) {
                if seen.insert(addr.to_ascii_lowercase()) {
                    out.push(SavedServer {
                        name: format!("{id} auto-join"),
                        address: addr,
                        source: "instance".into(),
                    });
                }
            }
        }
        let dat = game_dir.join("versions").join(id).join("servers.dat");
        for server in read_servers_dat(&dat) {
            if seen.insert(server.address.to_ascii_lowercase()) {
                out.push(server);
            }
        }
    }

    out
}

/// Ping multiple servers concurrently using native SLP over TCP.
pub fn ping_servers(servers: &[SavedServer], timeout: Duration) -> Vec<ServerPingEntry> {
    servers
        .par_iter()
        .map(|server| match ping::ping_server(&server.address, timeout) {
            Ok(status) => ServerPingEntry {
                name: server.name.clone(),
                address: server.address.clone(),
                source: server.source.clone(),
                status: Some(status),
                error: None,
            },
            Err(error) => ServerPingEntry {
                name: server.name.clone(),
                address: server.address.clone(),
                source: server.source.clone(),
                status: None,
                error: Some(error),
            },
        })
        .collect()
}

/// Read Minecraft's uncompressed NBT `servers.dat` file.
pub fn read_servers_dat(path: &Path) -> Vec<SavedServer> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    parse_servers_dat_bytes(&bytes).unwrap_or_default()
}

/// Pure uncompressed-NBT parser for Minecraft `servers.dat`.
pub fn parse_servers_dat_bytes(bytes: &[u8]) -> Option<Vec<SavedServer>> {
    let mut cursor = NbtCursor {
        data: bytes,
        pos: 0,
    };
    // Root must be TAG_Compound (10)
    if cursor.read_u8()? != 10 {
        return None;
    }
    let _root_name = cursor.read_string()?;
    let mut servers = Vec::new();
    loop {
        let tag = cursor.read_u8()?;
        if tag == 0 {
            break;
        }
        let name = cursor.read_string()?;
        if tag == 9 && name == "servers" {
            let elem_tag = cursor.read_u8()?;
            let count = cursor.read_i32()?.max(0) as usize;
            if elem_tag == 10 {
                for _ in 0..count.min(512) {
                    if let Some(entry) = read_server_compound(&mut cursor) {
                        servers.push(entry);
                    }
                }
            } else {
                for _ in 0..count.min(4096) {
                    cursor.skip_payload(elem_tag, 0)?;
                }
            }
        } else {
            cursor.skip_payload(tag, 0)?;
        }
    }
    Some(servers)
}

fn read_server_compound(cursor: &mut NbtCursor<'_>) -> Option<SavedServer> {
    let mut name = String::new();
    let mut ip = String::new();
    loop {
        let tag = cursor.read_u8()?;
        if tag == 0 {
            break;
        }
        let field = cursor.read_string()?;
        if tag == 8 && field == "name" {
            name = cursor.read_string()?;
        } else if tag == 8 && field == "ip" {
            ip = cursor.read_string()?;
        } else {
            cursor.skip_payload(tag, 0)?;
        }
    }
    let ip = ip.trim().to_string();
    if ip.is_empty() {
        return None;
    }
    let name = name.trim().to_string();
    Some(SavedServer {
        name: if name.is_empty() { ip.clone() } else { name },
        address: ip,
        source: "servers.dat".into(),
    })
}

struct NbtCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> NbtCursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        if end > self.data.len() {
            return None;
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn read_u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn read_u16(&mut self) -> Option<u16> {
        let bytes = self.take(2)?;
        Some(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn read_i32(&mut self) -> Option<i32> {
        let bytes = self.take(4)?;
        Some(i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn read_string(&mut self) -> Option<String> {
        let len = self.read_u16()? as usize;
        let bytes = self.take(len)?;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    fn skip_payload(&mut self, tag: u8, depth: usize) -> Option<()> {
        if depth > 32 {
            return None;
        }
        match tag {
            0 => Some(()),
            1 => self.take(1).map(|_| ()),
            2 => self.take(2).map(|_| ()),
            3 | 5 => self.take(4).map(|_| ()),
            4 | 6 => self.take(8).map(|_| ()),
            7 => {
                let len = self.read_i32()?.max(0) as usize;
                self.take(len).map(|_| ())
            }
            8 => {
                let len = self.read_u16()? as usize;
                self.take(len).map(|_| ())
            }
            9 => {
                let elem = self.read_u8()?;
                let len = self.read_i32()?.max(0) as usize;
                for _ in 0..len.min(65_536) {
                    self.skip_payload(elem, depth + 1)?;
                }
                Some(())
            }
            10 => {
                loop {
                    let child = self.read_u8()?;
                    if child == 0 {
                        break;
                    }
                    let _name = self.read_string()?;
                    self.skip_payload(child, depth + 1)?;
                }
                Some(())
            }
            11 => {
                let len = self.read_i32()?.max(0) as usize;
                self.take(len.checked_mul(4)?).map(|_| ())
            }
            12 => {
                let len = self.read_i32()?.max(0) as usize;
                self.take(len.checked_mul(8)?).map(|_| ())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nbt_string(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u16).to_be_bytes());
        out.extend_from_slice(s.as_bytes());
    }

    fn build_servers_dat(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(10); // root compound
        nbt_string(&mut out, "");
        out.push(9); // list
        nbt_string(&mut out, "servers");
        out.push(10); // element type = compound
        out.extend_from_slice(&(entries.len() as i32).to_be_bytes());
        for (name, ip) in entries {
            out.push(1); // TAG_Byte hidden
            nbt_string(&mut out, "hidden");
            out.push(0);
            out.push(8); // TAG_String name
            nbt_string(&mut out, "name");
            nbt_string(&mut out, name);
            out.push(8); // TAG_String ip
            nbt_string(&mut out, "ip");
            nbt_string(&mut out, ip);
            out.push(0); // end compound
        }
        out.push(0); // end root
        out
    }

    #[test]
    fn parses_uncompressed_servers_dat_nbt() {
        let raw = build_servers_dat(&[
            ("Hypixel", "mc.hypixel.net"),
            ("Local Dev", "127.0.0.1:25565"),
        ]);
        let parsed = parse_servers_dat_bytes(&raw).expect("valid servers.dat");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "Hypixel");
        assert_eq!(parsed[0].address, "mc.hypixel.net");
        assert_eq!(parsed[0].source, "servers.dat");
        assert_eq!(parsed[1].address, "127.0.0.1:25565");
    }

    #[test]
    fn bookmarks_round_trip_and_deduplicate_with_servers_dat() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path();
        add_bookmark(game, "mc.example.org:25565", Some("Survival")).unwrap();
        add_bookmark(game, "mc.example.org:25565", Some("Survival Renamed")).unwrap();
        assert_eq!(list_bookmarks(game).len(), 1);
        assert_eq!(list_bookmarks(game)[0].name, "Survival Renamed");

        let inst_dir = game.join("versions/1.21.4");
        fs::create_dir_all(&inst_dir).unwrap();
        fs::write(
            inst_dir.join("servers.dat"),
            build_servers_dat(&[
                ("Dup", "mc.example.org:25565"),
                ("Creative", "play.creative.test"),
            ]),
        )
        .unwrap();
        let all = list_all_servers(game, Some("1.21.4"));
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].source, "launcher");
        assert_eq!(all[1].address, "play.creative.test");
        assert_eq!(all[1].source, "servers.dat");

        assert!(remove_bookmark(game, "Survival Renamed").unwrap().is_some());
        assert!(list_bookmarks(game).is_empty());
        assert!(add_bookmark(game, "bad host with space", None).is_err());
    }
}
