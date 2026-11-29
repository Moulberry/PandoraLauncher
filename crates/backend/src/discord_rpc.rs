/// Discord Rich Presence via the local IPC protocol.
///
/// Discord exposes a local IPC endpoint (a named pipe on Windows, a Unix
/// domain socket on Linux/macOS).  The wire format is simple:
///   - 8-byte little-endian header:  [op: u32][len: u32]
///   - `len` bytes of UTF-8 JSON payload
///
/// Op codes:
///   0 = Handshake
///   1 = Frame (normal message)
///   2 = Close
///   3 = Ping
///   4 = Pong
///
/// After the handshake Discord replies with READY.  We then send a
/// SET_ACTIVITY command on every update and a CLOSE when we are done.
///
/// This module is intentionally kept dependency-free (uses only std + serde_json
/// which is already in the workspace).

use std::{
    io::{Read, Write},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};

// ── Minecraft's official Discord application-id ──────────────────────────────
// This is the registered application-id used by Discord to detect and display Minecraft,
// so Discord will show the original Minecraft game icon and "Playing Minecraft" text.
const MINECRAFT_APP_ID: u64 = 1402418491272986635;

// ── Wire helpers ──────────────────────────────────────────────────────────────

#[cfg(windows)]
mod pipe {
    use std::{
        fs::OpenOptions,
        io::{self, Read, Write},
    };

    pub struct DiscordPipe(std::fs::File);

    impl DiscordPipe {
        pub fn connect() -> Option<Self> {
            // Discord creates pipes \\.\\pipe\\discord-ipc-{0..9}
            for i in 0..10u32 {
                let path = format!(r"\\.\pipe\discord-ipc-{}", i);
                match OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&path)
                {
                    Ok(f) => return Some(Self(f)),
                    Err(_) => continue,
                }
            }
            None
        }
    }

    impl Read for DiscordPipe {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for DiscordPipe {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }
}

#[cfg(unix)]
mod pipe {
    use std::{
        env,
        io::{self, Read, Write},
        os::unix::net::UnixStream,
    };

    pub struct DiscordPipe(UnixStream);

    impl DiscordPipe {
        pub fn connect() -> Option<Self> {
            // Try XDG_RUNTIME_DIR, TMPDIR, TMP, TEMP, /tmp
            let runtime = env::var("XDG_RUNTIME_DIR")
                .or_else(|_| env::var("TMPDIR"))
                .or_else(|_| env::var("TMP"))
                .or_else(|_| env::var("TEMP"))
                .unwrap_or_else(|_| "/tmp".to_string());

            for i in 0..10u32 {
                let path = format!("{}/discord-ipc-{}", runtime, i);
                match UnixStream::connect(&path) {
                    Ok(s) => return Some(Self(s)),
                    Err(_) => continue,
                }
            }
            None
        }
    }

    impl Read for DiscordPipe {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for DiscordPipe {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }
}

#[cfg(not(any(windows, unix)))]
mod pipe {
    use std::io::{self, Read, Write};

    pub struct DiscordPipe;

    impl DiscordPipe {
        pub fn connect() -> Option<Self> {
            None
        }
    }

    impl Read for DiscordPipe {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "not supported"))
        }
    }

    impl Write for DiscordPipe {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "not supported"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

use pipe::DiscordPipe;

fn write_packet(pipe: &mut DiscordPipe, op: u32, payload: &str) -> std::io::Result<()> {
    let bytes = payload.as_bytes();
    let len = bytes.len() as u32;
    let mut header = [0u8; 8];
    header[..4].copy_from_slice(&op.to_le_bytes());
    header[4..].copy_from_slice(&len.to_le_bytes());
    pipe.write_all(&header)?;
    pipe.write_all(bytes)?;
    pipe.flush()
}

fn read_packet(pipe: &mut DiscordPipe) -> std::io::Result<(u32, Value)> {
    let mut header = [0u8; 8];
    pipe.read_exact(&mut header)?;
    let op = u32::from_le_bytes(header[..4].try_into().unwrap());
    let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    let mut body = vec![0u8; len];
    pipe.read_exact(&mut body)?;
    let val: Value = serde_json::from_slice(&body)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok((op, val))
}

// ── Public API ────────────────────────────────────────────────────────────────

/// A live Discord RPC connection.  Drop to clear the activity and close.
pub struct DiscordRpc {
    inner: Arc<Mutex<Option<DiscordPipe>>>,
}

impl DiscordRpc {
    /// Connect to Discord and perform the handshake.
    /// Returns `None` if Discord is not running or the handshake fails.
    pub fn connect() -> Option<Self> {
        let mut pipe = DiscordPipe::connect()?;

        // Op 0 = Handshake
        let handshake = json!({ "v": 1, "client_id": MINECRAFT_APP_ID.to_string() }).to_string();
        write_packet(&mut pipe, 0, &handshake).ok()?;

        // Expect READY response
        let (op, _body) = read_packet(&mut pipe).ok()?;
        if op != 1 {
            // Not a Frame — something went wrong
            return None;
        }

        log::info!("[DiscordRPC] Connected and handshake complete");

        Some(Self {
            inner: Arc::new(Mutex::new(Some(pipe))),
        })
    }

    /// Update the "Playing Minecraft" activity shown in Discord.
    ///
    /// * `instance_name` — instance name shown as the detail line
    /// * `mc_version`    — Minecraft version shown as the state line
    /// * `game_pid`      — PID of the game process (javaw.exe), not the launcher
    pub fn set_activity(&self, instance_name: &str, mc_version: &str, game_pid: u32) {
        let start_ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let pid = if game_pid > 0 { game_pid } else { std::process::id() };

        // Build the SET_ACTIVITY command payload.
        // We mirror what the official Minecraft launcher sends so Discord
        // recognises the game and shows the Minecraft art / icon.
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": pid,
                "activity": {
                    "details": format!("Playing {}", instance_name),
                    "state": format!("Minecraft {}", mc_version),
                    "assets": {
                        "large_image": "minecraft",
                        "large_text": "Minecraft"
                    },
                    "timestamps": {
                        "start": start_ts
                    },
                    "type": 0
                }
            },
            "nonce": uuid_nonce()
        })
        .to_string();

        let mut guard = self.inner.lock().unwrap();
        if let Some(pipe) = guard.as_mut() {
            if let Err(e) = write_packet(pipe, 1, &payload) {
                log::warn!("[DiscordRPC] Failed to set activity: {:?}", e);
                // The connection is broken — drop it so the next tick won't retry
                *guard = None;
            } else {
                // Drain any reply (non-blocking best-effort)
                // We don't need to do anything with it.
                let _ = read_packet(pipe);
            }
        }
    }

    /// Clear the activity and send CLOSE.
    fn close_inner(pipe: &mut DiscordPipe) {
        let clear = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": null },
            "nonce": uuid_nonce()
        })
        .to_string();
        let _ = write_packet(pipe, 1, &clear);
        let _ = write_packet(pipe, 2, "{}"); // Op 2 = Close
    }
}

impl Drop for DiscordRpc {
    fn drop(&mut self) {
        let mut guard = self.inner.lock().unwrap();
        if let Some(ref mut pipe) = *guard {
            Self::close_inner(pipe);
        }
        *guard = None;
        log::info!("[DiscordRPC] Connection closed");
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Generate a simple string nonce for Discord RPC messages.
fn uuid_nonce() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("pandora-{}", ts)
}

// ── Manager ───────────────────────────────────────────────────────────────────

/// Per-backend Discord RPC manager.
/// Keeps at most one live connection and reconnects lazily on the next
/// game launch if Discord was not running before.
pub struct DiscordRpcManager {
    connection: Mutex<Option<DiscordRpc>>,
}

impl Default for DiscordRpcManager {
    fn default() -> Self {
        Self {
            connection: Mutex::new(None),
        }
    }
}

impl DiscordRpcManager {
    /// Call this when a Minecraft instance starts.
    pub fn on_game_started(&self, instance_name: &str, mc_version: &str, game_pid: u32) {
        let mut guard = self.connection.lock().unwrap();
        // Try to (re-)connect if we don't have a live connection
        if guard.is_none() {
            *guard = DiscordRpc::connect();
        }
        if let Some(rpc) = guard.as_ref() {
            rpc.set_activity(instance_name, mc_version, game_pid);
        }
    }

    /// Call this when all Minecraft instances have stopped.
    pub fn on_all_games_stopped(&self) {
        let mut guard = self.connection.lock().unwrap();
        // Drop the connection — the Drop impl sends CLOSE + clears the activity
        *guard = None;
    }
}
