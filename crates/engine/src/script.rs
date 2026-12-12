//! Luau scripting inside the game loop. A script runs as a coroutine that waits on frames or
//! ticks and calls the same live-link methods as `lingerctl`. Its world changes go through the
//! normal path, so they land in the session log on the frame and tick they happened; replays play
//! the log and never re-run scripts.
//!
//! Luau has no file, process or network access, and `require` is removed. A script that runs
//! longer than the time budget without yielding is stopped.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::thread::ThreadStatus;
use mlua::{Lua, LuaSerdeExt, MultiValue, Thread, Value as LuaValue, VmState};
use serde_json::{Value, json};

pub const BUDGET: Duration = Duration::from_millis(50);

pub type Slot = Rc<RefCell<Option<Result<Value, String>>>>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wait {
    Frame(u64),
    Tick(u64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Running,
    Finished,
    Failed,
    Stopped,
}

pub struct Script {
    pub id: u64,
    pub name: String,
    pub lua: Lua,
    pub thread: Thread,
    pub wait: Wait,
    pub state: State,
    pub log: Rc<RefCell<Vec<String>>>,
    pub result: Value,
    pub error: Option<String>,
    pub slots: HashMap<u64, Slot>,
    pub next_slot: u64,
    pub started_frame: u64,
    pub deadline: Rc<Cell<Instant>>,
    /// Link requests waiting for this script to end.
    pub waiters: Vec<crate::engine::Reply>,
}

const PRELUDE: &str = r#"
require = nil
function wait_frames(n) coroutine.yield("frames", n or 1) end
function wait_ticks(n) coroutine.yield("ticks", n or 1) end
function wait_seconds(s) coroutine.yield("ticks", math.max(1, math.floor(s * 60 + 0.5))) end
function call(method, params)
  local h = _call(method, params or {})
  while not _done(h) do coroutine.yield("frames", 1) end
  return _take(h)
end
function set(name, value) return call("param.set", {name = name, value = value}) end
function get(name) return call("param.get", {name = name}).value end
function place(t) return call("scene.place", t) end
function move(t) return call("scene.move", t) end
function remove(id) return call("scene.remove", {id = id}) end
function light(t) return call("scene.light", t) end
function capture(t) return call("frame", t or {}) end
function probe_light(t) return call("probe.light", t) end
function state() return call("state", {}) end
"#;

impl Script {
    pub fn new(id: u64, name: &str, source: &str, frame: u64) -> mlua::Result<Self> {
        let lua = Lua::new();
        let log = Rc::new(RefCell::new(Vec::new()));
        let l2 = log.clone();
        lua.globals().set(
            "print",
            lua.create_function(move |_, args: MultiValue| {
                let s: Vec<String> = args.iter().map(|v| v.to_string().unwrap_or_else(|_| format!("{v:?}"))).collect();
                l2.borrow_mut().push(s.join("\t"));
                Ok(())
            })?,
        )?;
        let deadline = Rc::new(Cell::new(Instant::now() + BUDGET));
        let d2 = deadline.clone();
        lua.set_interrupt(move |_| {
            if Instant::now() > d2.get() {
                Err(mlua::Error::runtime("script ran past its time budget without yielding (use wait_frames)"))
            } else {
                Ok(VmState::Continue)
            }
        });
        lua.load(PRELUDE).set_name("prelude").exec()?;
        let f = lua.load(source).set_name(name).into_function()?;
        let thread = lua.create_thread(f)?;
        Ok(Self {
            id,
            name: name.to_string(),
            lua,
            thread,
            wait: Wait::Frame(frame),
            state: State::Running,
            log,
            result: Value::Null,
            error: None,
            slots: HashMap::new(),
            next_slot: 1,
            started_frame: frame,
            deadline,
            waiters: Vec::new(),
        })
    }

    pub fn due(&self, frame: u64, tick: u64, in_tick: bool) -> bool {
        self.state == State::Running
            && match self.wait {
                Wait::Frame(f) => !in_tick && frame >= f,
                Wait::Tick(t) => in_tick && tick >= t,
            }
    }

    /// Resume once. `call` handles a live-link request made by the script.
    pub fn resume(&mut self, frame: u64, tick: u64, call: &mut dyn FnMut(&str, Value, Slot)) {
        self.deadline.set(Instant::now() + BUDGET);
        let slots = RefCell::new(&mut self.slots);
        let next = Cell::new(self.next_slot);
        let thread = self.thread.clone();
        let r: mlua::Result<MultiValue> = self.lua.scope(|scope| {
            let g = self.lua.globals();
            g.set(
                "_call",
                scope.create_function_mut(|lua, (m, p): (String, LuaValue)| {
                    let params: Value = lua.from_value(p)?;
                    let id = next.get();
                    next.set(id + 1);
                    let slot: Slot = Rc::new(RefCell::new(None));
                    slots.borrow_mut().insert(id, slot.clone());
                    call(&m, params, slot);
                    Ok(id)
                })?,
            )?;
            g.set(
                "_done",
                scope.create_function(|_, id: u64| Ok(slots.borrow().get(&id).is_none_or(|s| s.borrow().is_some())))?,
            )?;
            g.set(
                "_take",
                scope.create_function(|lua, id: u64| {
                    let s =
                        slots.borrow_mut().remove(&id).ok_or_else(|| mlua::Error::runtime("unknown call handle"))?;
                    let v = s.borrow_mut().take().unwrap_or(Ok(Value::Null));
                    match v {
                        Ok(v) => lua.to_value(&v),
                        Err(e) => Err(mlua::Error::runtime(e)),
                    }
                })?,
            )?;
            thread.resume::<MultiValue>(())
        });
        self.next_slot = next.get();
        match r {
            Ok(vals) => {
                if thread.status() == ThreadStatus::Resumable {
                    let kind = vals.front().and_then(|v| v.to_string().ok()).unwrap_or_default();
                    let n = vals
                        .get(1)
                        .and_then(|v| v.as_number().or(v.as_integer().map(|i| i as f64)))
                        .unwrap_or(1.0)
                        .max(0.0) as u64;
                    self.wait =
                        if kind == "ticks" { Wait::Tick(tick + n.max(1)) } else { Wait::Frame(frame + n.max(1)) };
                } else {
                    self.state = State::Finished;
                    self.result = vals.front().and_then(|v| self.lua.from_value(v.clone()).ok()).unwrap_or(Value::Null);
                }
            }
            Err(e) => {
                self.state = State::Failed;
                self.error = Some(e.to_string());
            }
        }
    }

    pub fn status(&self) -> Value {
        json!({
            "id": self.id, "name": self.name,
            "state": format!("{:?}", self.state).to_lowercase(),
            "started_frame": self.started_frame,
            "log": *self.log.borrow(),
            "result": self.result, "error": self.error,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_wait_call_and_return() {
        let src = r#"
            wait_frames(2)
            local v = call("echo", {x = 1})
            wait_ticks(3)
            print("got", v.x)
            return v.x + 1
        "#;
        let mut s = Script::new(1, "t", src, 0).unwrap();
        let mut calls = Vec::new();
        let mut handler = |m: &str, p: Value, slot: Slot| {
            calls.push(m.to_string());
            *slot.borrow_mut() = Some(Ok(p));
        };
        s.resume(0, 0, &mut handler);
        assert_eq!(s.wait, Wait::Frame(2));
        s.resume(2, 10, &mut handler);
        assert_eq!(s.wait, Wait::Tick(13));
        assert!(!s.due(3, 12, true) && s.due(3, 13, true));
        s.resume(3, 13, &mut handler);
        assert_eq!(s.state, State::Finished);
        assert_eq!(s.result, json!(2));
        assert_eq!(calls, vec!["echo"]);
        assert_eq!(s.log.borrow()[0], "got\t1");
    }

    #[test]
    fn scripts_cannot_reach_files_and_runaways_stop() {
        let mut s = Script::new(1, "t", "return io == nil and require == nil", 0).unwrap();
        s.resume(0, 0, &mut |_, _, _| {});
        assert_eq!(s.result, json!(true));
        let mut s = Script::new(2, "t", "while true do end", 0).unwrap();
        s.resume(0, 0, &mut |_, _, _| {});
        assert_eq!(s.state, State::Failed);
    }
}
