//! IF11 live link transport: newline-delimited JSON requests and replies over TCP.
//!
//! A request is one line: `{"id": 7, "method": "param.set", "params": {...}}`.
//! A reply is one line: `{"id": 7, "ok": true, "result": ...}` or `{"id": 7, "ok": false, "error": "..."}`.
//! Replies may arrive out of order: a frame capture replies only after the frame has been rendered.
//!
//! The server side never blocks the game loop. Connection threads parse requests and hand them to
//! the game through a channel that the frame loop drains with `try_recv`.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use crossbeam_channel::{Receiver, Sender, unbounded};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DEFAULT_ADDR: &str = "127.0.0.1:47800";
/// An agent's headless game binds an ephemeral port (`127.0.0.1:0`) and writes the address it got
/// here, relative to the working folder, so agents never reach the player's game on DEFAULT_ADDR.
pub const AGENT_ADDR_FILE: &str = "sessions/agent.addr";

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub result: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One request waiting to be answered by the game.
pub struct Incoming {
    pub method: String,
    pub params: Value,
    pub reply: Replier,
    pub received: Instant,
}

/// Answers exactly one request. Dropping it unanswered sends an error so clients never hang.
pub struct Replier {
    id: u64,
    out: Option<Sender<String>>,
}

impl Replier {
    pub fn ok(mut self, result: Value) {
        self.send(Response { id: self.id, ok: true, result, error: None });
    }
    pub fn err(mut self, error: impl Into<String>) {
        self.send(Response { id: self.id, ok: false, result: Value::Null, error: Some(error.into()) });
    }
    fn send(&mut self, r: Response) {
        if let Some(out) = self.out.take() {
            let _ = out.send(serde_json::to_string(&r).unwrap_or_default());
        }
    }
}

impl Drop for Replier {
    fn drop(&mut self) {
        if self.out.is_some() {
            let id = self.id;
            self.send(Response { id, ok: false, result: Value::Null, error: Some("request dropped by game".into()) });
        }
    }
}

pub struct LinkServer {
    pub rx: Receiver<Incoming>,
    pub addr: SocketAddr,
}

impl LinkServer {
    pub fn start(addr: &str) -> Result<Self> {
        let listener = TcpListener::bind(addr).with_context(|| format!("binding live link on {addr}"))?;
        let addr = listener.local_addr()?;
        let (tx, rx) = unbounded();
        std::thread::Builder::new().name("link-accept".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let tx = tx.clone();
                let _ = std::thread::Builder::new().name("link-conn".into()).spawn(move || serve(stream, tx));
            }
        })?;
        Ok(Self { rx, addr })
    }
}

fn serve(stream: TcpStream, tx: Sender<Incoming>) {
    let _ = stream.set_nodelay(true);
    let Ok(write_half) = stream.try_clone() else { return };
    let (out_tx, out_rx) = unbounded::<String>();
    let writer = std::thread::spawn(move || {
        let mut w = write_half;
        for line in out_rx {
            if w.write_all(line.as_bytes()).and_then(|_| w.write_all(b"\n")).is_err() {
                break;
            }
        }
    });
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Request>(&line) {
            Ok(req) => {
                let inc = Incoming {
                    method: req.method,
                    params: req.params,
                    reply: Replier { id: req.id, out: Some(out_tx.clone()) },
                    received: Instant::now(),
                };
                if tx.send(inc).is_err() {
                    break;
                }
            }
            Err(e) => {
                let r = Response { id: 0, ok: false, result: Value::Null, error: Some(format!("bad request: {e}")) };
                let _ = out_tx.send(serde_json::to_string(&r).unwrap_or_default());
            }
        }
    }
    drop(out_tx);
    let _ = writer.join();
}

/// Blocking client used by `lingerctl` and tests.
pub struct LinkClient {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    next_id: AtomicU64,
}

impl LinkClient {
    pub fn connect(addr: &str) -> Result<Self> {
        let sa: SocketAddr = addr.to_socket_addrs()?.next().ok_or_else(|| anyhow!("no address for {addr}"))?;
        let s = TcpStream::connect_timeout(&sa, Duration::from_secs(2))
            .with_context(|| format!("connecting to the game's live link at {addr} (is it running?)"))?;
        s.set_nodelay(true)?;
        Ok(Self { reader: BufReader::new(s.try_clone()?), writer: s, next_id: AtomicU64::new(1) })
    }

    /// Connect, retrying until `timeout` passes. Useful right after launching the game.
    pub fn connect_wait(addr: &str, timeout: Duration) -> Result<Self> {
        let start = Instant::now();
        loop {
            match Self::connect(addr) {
                Ok(c) => return Ok(c),
                Err(e) if start.elapsed() > timeout => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    pub fn call(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = Request { id, method: method.to_string(), params };
        let mut line = serde_json::to_string(&req)?;
        line.push('\n');
        self.writer.write_all(line.as_bytes())?;
        self.reader.get_ref().set_read_timeout(Some(timeout))?;
        loop {
            let mut buf = String::new();
            let n = self.reader.read_line(&mut buf).context("waiting for reply")?;
            if n == 0 {
                bail!("game closed the connection");
            }
            let resp: Response = serde_json::from_str(&buf)?;
            if resp.id != id {
                continue;
            }
            return if resp.ok { Ok(resp.result) } else { Err(anyhow!(resp.error.unwrap_or_default())) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_reply_round_trip_and_dropped_requests_error() {
        let server = LinkServer::start("127.0.0.1:0").unwrap();
        let addr = server.addr.to_string();
        let t = std::thread::spawn(move || {
            for inc in server.rx.iter().take(2) {
                match inc.method.as_str() {
                    "echo" => inc.reply.ok(inc.params),
                    _ => drop(inc.reply),
                }
            }
        });
        let mut c = LinkClient::connect(&addr).unwrap();
        let v = c.call("echo", serde_json::json!({"a": 1}), Duration::from_secs(5)).unwrap();
        assert_eq!(v["a"], 1);
        assert!(c.call("other", Value::Null, Duration::from_secs(5)).is_err());
        t.join().unwrap();
    }
}
