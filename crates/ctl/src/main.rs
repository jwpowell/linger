//! lingerctl: drive a running Linger dev build over the live link (IF11).
//!
//!   lingerctl help                          list the game's methods
//!   lingerctl <method> [key=value ...]      call any method; values parse as JSON when they can
//!   lingerctl <method> '{"json": "params"}' call with a JSON object
//!   lingerctl set <name> <value>            param.set
//!   lingerctl get <name>                    param.get
//!   lingerctl frame [path] [key=value ...]  capture a frame (path defaults to the captures folder)
//!   lingerctl script <file.luau> [--wait]   run a Luau script in the game
//!   lingerctl wait [seconds]                wait until the game answers
//!   lingerctl notes [session-dir]           build the playtest notes batch (batch.md, batch.html); offline
//!
//! Options: --addr HOST:PORT (or LINGER_LINK), --player, --timeout SECONDS (default 60).
//! Without --addr or LINGER_LINK it talks to the headless game whose address is in
//! sessions/agent.addr. It reaches the player's windowed game (127.0.0.1:47800) only with --player.

mod batch;

use std::time::Duration;

use anyhow::{Context, Result, bail};
use linger_link::{AGENT_ADDR_FILE, DEFAULT_ADDR, LinkClient};
use serde_json::{Map, Value, json};

fn parse_value(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.to_string()))
}

fn kv_params(args: &[String]) -> Result<Value> {
    if args.len() == 1 && args[0].trim_start().starts_with('{') {
        return Ok(serde_json::from_str(&args[0])?);
    }
    let mut m = Map::new();
    for a in args {
        let (k, v) = a.split_once('=').with_context(|| format!("expected key=value, got {a}"))?;
        m.insert(k.to_string(), parse_value(v));
    }
    Ok(Value::Object(m))
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut addr = std::env::var("LINGER_LINK").ok();
    let mut timeout = 60.0f64;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--addr" => {
                addr = Some(args.get(i + 1).context("--addr needs a value")?.clone());
                args.drain(i..i + 2);
            }
            "--player" => {
                addr = Some(DEFAULT_ADDR.to_string());
                args.remove(i);
            }
            "--timeout" => {
                timeout = args.get(i + 1).context("--timeout needs a value")?.parse()?;
                args.drain(i..i + 2);
            }
            _ => i += 1,
        }
    }
    let addr = match addr {
        Some(a) => a,
        None => match std::fs::read_to_string(AGENT_ADDR_FILE) {
            Ok(a) => a.trim().to_string(),
            Err(_) => String::new(),
        },
    };
    let Some(cmd) = args.first().cloned() else {
        bail!("usage: lingerctl <method> [key=value ...]   (try: lingerctl help)");
    };
    let rest = &args[1..];
    let t = Duration::from_secs_f64(timeout);

    if cmd == "notes" {
        let dir = match rest.first() {
            Some(d) => std::path::PathBuf::from(d),
            None => batch::latest_session(std::path::Path::new("sessions"))?,
        };
        println!("{}", serde_json::to_string_pretty(&batch::build(&dir)?)?);
        return Ok(());
    }

    if addr.is_empty() {
        bail!(
            "no game address: start a headless game (it writes {AGENT_ADDR_FILE}), pass --addr, \
             or pass --player to reach the player's windowed game"
        );
    }

    if cmd == "wait" {
        let secs = rest.first().map(|s| s.parse()).transpose()?.unwrap_or(30.0);
        let mut c = LinkClient::connect_wait(&addr, Duration::from_secs_f64(secs))?;
        let v = c.call("ping", json!({}), t)?;
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }

    let (method, params) = match cmd.as_str() {
        "set" => {
            let [name, value] = rest else { bail!("usage: lingerctl set <name> <value>") };
            ("param.set".to_string(), json!({"name": name, "value": parse_value(value)}))
        }
        "get" => {
            let [name] = rest else { bail!("usage: lingerctl get <name>") };
            ("param.get".to_string(), json!({"name": name}))
        }
        "frame" => {
            let (path, kv) = match rest.first() {
                Some(p) if !p.contains('=') && !p.starts_with('{') => (Some(p.clone()), &rest[1..]),
                _ => (None, rest),
            };
            let mut p = kv_params(kv)?;
            if let Some(path) = path {
                let abs = std::path::absolute(&path)?;
                p["path"] = json!(abs.display().to_string());
            }
            ("frame".to_string(), p)
        }
        "script" => {
            let file = rest.first().context("usage: lingerctl script <file.luau> [--wait]")?;
            let source = std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
            let wait = rest.iter().any(|a| a == "--wait");
            ("script.run".to_string(), json!({"source": source, "name": file, "wait": wait}))
        }
        m => (m.to_string(), kv_params(rest)?),
    };

    let mut c = LinkClient::connect(&addr)?;
    let v = c.call(&method, params, t)?;
    if method == "help" {
        for m in v.as_array().into_iter().flatten() {
            println!("{:<15} {}", m["method"].as_str().unwrap_or(""), m["params"].as_str().unwrap_or(""));
        }
    } else {
        println!("{}", serde_json::to_string_pretty(&v)?);
    }
    Ok(())
}
