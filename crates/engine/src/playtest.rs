//! In-game playtest controls and the on-screen text that goes with them (PG1 feedback: the player
//! never types live-link commands). Every control commits the same session changes the live link
//! would (time, camera, lamp, eye settle), so a playtest replays exactly (I17). Dev builds only.
use anyhow::Result;

use crate::engine::Engine;
use crate::player::Camera;
use crate::scene::DevOp;
use crate::session::Change;

/// Named times of day the T key steps through.
pub const TIMES: [(&str, f64); 6] =
    [("dawn", 6.0), ("morning", 9.0), ("noon", 12.0), ("afternoon", 16.5), ("dusk", 19.25), ("night", 22.0)];

/// A ready-made situation: where to stand (offset from the spawn point, x and z in metres),
/// where to look, the time and the lamp.
#[derive(Clone, Debug)]
pub struct Scenario {
    pub name: &'static str,
    pub offset: [f64; 2],
    pub yaw_deg: f64,
    pub pitch_deg: f64,
    pub hour: f64,
    pub lamp: bool,
    /// Send a flood's tail down the wash on arrival (G2).
    pub stream: bool,
    /// Set a storm front this far upwind on arrival (km; 0 for none) (W5).
    pub front_km: f64,
}

/// The scenarios on the number keys: in a generated region (W6) its suggested stops, found by
/// rules on its fields (linger_planet::stops), in the morning; otherwise the fixed site's nine.
pub fn scenarios(seed: u64) -> Vec<Scenario> {
    let Some(rw) = crate::worldgen::region(seed) else {
        return SCENARIOS.to_vec();
    };
    let mut out = vec![Scenario { name: "Where you started", ..SCENARIOS[0].clone() }];
    out.extend(rw.stops.iter().map(|s| Scenario {
        name: s.name,
        offset: [s.x, s.z],
        // Camera yaw 0 looks toward -z, 90 toward +x (player.rs forward()).
        yaw_deg: s.look[0].atan2(-s.look[1]).to_degrees(),
        pitch_deg: -4.0,
        hour: 9.5,
        lamp: false,
        stream: false,
        front_km: 0.0,
    }));
    out
}

pub const SCENARIOS: [Scenario; 9] = [
    Scenario {
        name: "Spawn at noon",
        offset: [0.0, 0.0],
        yaw_deg: 0.0,
        pitch_deg: -5.0,
        hour: 12.0,
        lamp: false,
        stream: false,
        front_km: 0.0,
    },
    Scenario {
        name: "Pavement close-up, mid-morning",
        offset: [-2.0, 3.0],
        yaw_deg: 120.0,
        pitch_deg: -55.0,
        hour: 10.0,
        lamp: false,
        stream: false,
        front_km: 0.0,
    },
    Scenario {
        name: "Across the wash, late afternoon",
        offset: [20.0, 12.0],
        yaw_deg: 200.0,
        pitch_deg: -3.0,
        hour: 16.5,
        lamp: false,
        stream: false,
        front_km: 0.0,
    },
    Scenario {
        name: "Shrubs at dusk",
        offset: [6.0, 8.0],
        yaw_deg: 75.0,
        pitch_deg: -12.0,
        hour: 19.25,
        lamp: false,
        stream: false,
        front_km: 0.0,
    },
    Scenario {
        name: "Lamp at night",
        offset: [0.0, 0.0],
        yaw_deg: 0.0,
        pitch_deg: -15.0,
        hour: 22.0,
        lamp: true,
        stream: false,
        front_km: 0.0,
    },
    Scenario {
        name: "Dawn over the wash",
        offset: [6.0, 8.0],
        yaw_deg: 90.0,
        pitch_deg: -2.0,
        hour: 6.0,
        lamp: false,
        stream: false,
        front_km: 0.0,
    },
    // Bed sand in the wash, morning sun low enough to model a hole (G1).
    Scenario {
        name: "Dig in the wash sand",
        offset: [-8.0, -5.0],
        yaw_deg: 200.0,
        pitch_deg: -55.0,
        hour: 9.5,
        lamp: false,
        stream: false,
        front_km: 0.0,
    },
    // On the bank above the wash where a flood's tail comes down it (G2): watch it, dig in its
    // path, dam it with thrown spoil.
    Scenario {
        name: "A stream in the wash",
        offset: [-12.4, 3.4],
        yaw_deg: 290.0,
        pitch_deg: -30.0,
        hour: 15.0,
        lamp: false,
        stream: true,
        front_km: 0.0,
    },
    // On the open bed of the wash looking upwind as a storm's line comes in (W5): the deck is
    // already overhead, the line's towers on the horizon; its gust front reaches the site in
    // about ten minutes and the rain soon after (or press ] to move the clock on).
    Scenario {
        name: "A storm front coming in",
        offset: [-8.0, -2.0],
        yaw_deg: 250.0, // replaced by the front's bearing once it is brought
        pitch_deg: 8.0,
        hour: 15.0,
        lamp: false,
        stream: false,
        front_km: 9.0,
    },
];

pub const HELP: &[&str] = &[
    "WASD / arrows  walk     Shift  brisk walk     click  capture mouse to look (Esc frees it)",
    "[ / ]  time -/+ 30 min (Shift: 5 min)     T  next time of day",
    "F (or click while looking)  spade: dig where you look, F again throws the load     R  rain on/off",
    "G  a flood's tail comes down the wash (it dwindles over the next hour); G again stops it",
    "E  hands: lift a stone you look at (E again sets it down where you look); too heavy, and you shove it",
    // B (field tints) and I (why is this here) still work as dev keys but are off the help: the
    // playtest is about how the place feels, not its reasons (PG-G).
    "V  switches between the realistic view and the clay form view (T6)",
    "C  a storm front comes in from upwind (half an hour away; ] moves the clock on); C again clears it",
    "1-9  scenarios, or in a generated region its stops (below)     L  lamp     N  write a note     H  hide this help",
];

impl Engine {
    pub fn hour_now(&self) -> f64 {
        self.clock(self.planet_time()).1
    }

    /// Jump the clock to `hour` today (or later today) and let the eye catch up at once, as the
    /// live link's env.time does.
    pub fn set_hour(&mut self, hour: f64) -> Result<()> {
        let natural = self.planet_time() - self.scene.time_offset_s;
        let offset_s = self.orbit.time_at_hour(natural, hour.rem_euclid(24.0)) - natural;
        self.commit(Change::Dev { op: DevOp::Time { offset_s } })?;
        self.commit(Change::EyeSettle)?;
        Ok(())
    }

    pub fn scenario(&mut self, s: &Scenario, spawn: &Camera) -> Result<()> {
        let mut c = self.camera.clone();
        c.pos = [spawn.pos[0] + s.offset[0], spawn.pos[1], spawn.pos[2] + s.offset[1]];
        c.yaw = s.yaw_deg.to_radians().rem_euclid(std::f64::consts::TAU);
        c.pitch = s.pitch_deg.to_radians().clamp(-1.5, 1.5);
        // Walking, not a floating dev view: the player stands on the ground there.
        c.free = false;
        self.commit(Change::Camera { camera: c })?;
        if self.camera.lamp != s.lamp {
            self.commit(Change::Lamp { on: s.lamp })?;
        }
        if s.stream && self.scene.weather.stream_l_s == 0.0 {
            self.commit(Change::Dev {
                op: DevOp::Weather {
                    cloud_cover: None,
                    wind_speed: None,
                    wind_dir_deg: None,
                    rain_mm_h: None,
                    stream_l_s: Some(30.0),
                },
            })?;
        }
        self.set_hour(s.hour)?;
        if s.front_km > 0.0 {
            self.bring_front(s.front_km)?;
            // Face the front, whichever way the wind blows in this world.
            if let Some(f) = self.scene.weather.front {
                let mut c = self.camera.clone();
                c.yaw = f.from_deg.to_radians().rem_euclid(std::f64::consts::TAU);
                self.commit(Change::Camera { camera: c })?;
            }
        }
        Ok(())
    }
}

/// What the HUD shows: the time, help, the note being typed, and short confirmations.
pub struct Hud {
    /// Drawn at all: on in the windowed game, off headless unless asked (hud.show).
    pub visible: bool,
    pub help: bool,
    /// The note being typed (id, text so far).
    pub note: Option<(u32, String)>,
    /// A confirmation and the frame it was posted; shown for TOAST_FRAMES. Counted in frames, not
    /// wall time, so a replay draws the same HUD.
    toast: Option<(String, Option<u64>)>,
    /// Lines the game keeps current under the clock (the spade's state).
    pub status: Vec<String>,
    /// The scenarios' names, in key order (scenarios()).
    pub scenarios: Vec<String>,
    /// The "why is this here" readout is on (I), and its lines for the ground the player looks at,
    /// which the game keeps current.
    pub why_on: bool,
    pub why: Vec<String>,
}

const TOAST_FRAMES: u64 = 240;

impl Hud {
    pub fn new(visible: bool) -> Self {
        let scenarios = SCENARIOS.iter().map(|s| s.name.to_string()).collect();
        Self {
            visible,
            help: true,
            note: None,
            toast: None,
            status: Vec::new(),
            scenarios,
            why_on: false,
            why: Vec::new(),
        }
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), None));
    }

    /// The lines to draw this frame, top left.
    pub fn lines(&mut self, hour: f64, frame: u64) -> Vec<String> {
        if !self.visible {
            return Vec::new();
        }
        let h = hour.rem_euclid(24.0);
        let mut out = vec![format!("{:02}:{:02}", h.floor() as u32, ((h.fract() * 60.0).floor() as u32).min(59))];
        out.extend(self.status.iter().cloned());
        if self.why_on && !self.why.is_empty() {
            out.push(String::new());
            out.push("WHY IS THIS HERE (the ground you look at; I hides)".into());
            out.extend(self.why.iter().map(|l| format!("  {l}")));
        }
        if let Some((id, text)) = &self.note {
            out.push(String::new());
            out.push(format!("NOTE {id}: {text}_"));
            out.push("Enter saves, Esc saves as is, #word adds a tag".into());
        }
        if let Some((t, at)) = &mut self.toast {
            let at = *at.get_or_insert(frame);
            if frame < at + TOAST_FRAMES {
                out.push(String::new());
                out.push(t.clone());
            }
        }
        if self.help {
            out.push(String::new());
            out.extend(HELP.iter().map(|s| s.to_string()));
            for (i, s) in self.scenarios.iter().enumerate() {
                out.push(format!("  {}  {}", i + 1, s));
            }
        }
        out
    }
}

/// A playtest control, from a key in the windowed game or from the live link (hud.key), so the
/// agent drives the same path the player does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    /// Move the clock by this many hours.
    Time(f64),
    NextTime,
    Help,
    Scenario(usize),
    /// Work the spade where the player looks (G1).
    Spade,
    /// Start or stop a desert thunderstorm's rain (G2), until the weather front (W5) brings it.
    Rain,
    /// Send the tail of a flood down the wash from a storm upstream (G2).
    Stream,
    /// The hands: lift, set down or shove the stone where the player looks (G3).
    Hand,
    /// Bring a storm front in from upwind, or clear it (W5).
    Front,
    /// Switch between the realistic view and the clay form view (T6).
    View,
    /// Tint the form view with the next handed-down field (T6).
    FieldTint,
    /// Show or hide why the ground the player looks at is as it is (T6).
    Why,
}

impl Control {
    /// From a key name (winit KeyCode spelling: BracketLeft, KeyT, Digit3 ...); `fine` is Shift.
    pub fn from_key(name: &str, fine: bool) -> Option<Self> {
        let step = if fine { 5.0 / 60.0 } else { 0.5 };
        Some(match name {
            "BracketLeft" => Control::Time(-step),
            "BracketRight" => Control::Time(step),
            "KeyT" => Control::NextTime,
            "KeyH" => Control::Help,
            "KeyF" => Control::Spade,
            "KeyR" => Control::Rain,
            "KeyG" => Control::Stream,
            "KeyE" => Control::Hand,
            "KeyC" => Control::Front,
            "KeyV" => Control::View,
            "KeyB" => Control::FieldTint,
            "KeyI" => Control::Why,
            d if d.len() == 6 && d.starts_with("Digit") => {
                let n: usize = d[5..].parse().ok()?;
                if !(1..=SCENARIOS.len()).contains(&n) {
                    return None;
                }
                Control::Scenario(n - 1)
            }
            _ => return None,
        })
    }
}

impl Engine {
    pub fn control(&mut self, c: Control) -> Result<()> {
        match c {
            Control::Time(dh) => {
                let h = self.hour_now() + dh;
                self.set_hour(h)?;
            }
            Control::NextTime => {
                let h = self.hour_now();
                let next = TIMES.iter().find(|t| t.1 > h + 0.05).unwrap_or(&TIMES[0]);
                self.hud.toast(format!("Time: {}", next.0));
                self.set_hour(next.1)?;
            }
            Control::Help => self.hud.help = !self.hud.help,
            Control::Why => {
                self.hud.why_on = !self.hud.why_on;
                if self.hud.why_on && crate::worldgen::region(self.seed).is_none() {
                    self.hud.toast("Why is this here: only in a generated region");
                }
            }
            Control::View => {
                let form = self.params.i32(self.rp.view_mode) != 4;
                self.hud.toast(if form { "Form view: clay and sun shadows" } else { "Realistic view" });
                self.commit(Change::Param {
                    name: "render.view_mode".into(),
                    value: serde_json::json!(if form { 4 } else { 0 }),
                })?;
            }
            Control::FieldTint => {
                let names = crate::worldgen::FIELD_TINTS;
                let next = (self.params.i32(self.rp.field_tint).max(0) as usize + 1) % names.len();
                self.hud.toast(format!("Form view tint: {}", names[next]));
                self.commit(Change::Param { name: "render.field_tint".into(), value: serde_json::json!(next) })?;
                // The tint shows in the form view: switch to it.
                if self.params.i32(self.rp.view_mode) != 4 {
                    self.commit(Change::Param { name: "render.view_mode".into(), value: serde_json::json!(4) })?;
                }
            }
            Control::Spade => {
                self.spade_use()?;
            }
            Control::Hand => {
                self.hand_use()?;
            }
            Control::Front => {
                if self.scene.weather.front.is_some() {
                    self.hud.toast("The weather clears");
                    self.commit(Change::Dev { op: DevOp::Front { front: None } })?;
                } else {
                    let v = self.bring_front(20.0)?;
                    let min = v["arrives_in_min"].as_f64().unwrap_or(0.0);
                    self.hud.toast(format!("A storm front is coming in from upwind: about {min:.0} minutes away"));
                }
            }
            Control::Rain => {
                // A summer thunderstorm cell over a desert wash rains 25 to 75 mm/h for a short while.
                let on = self.scene.weather.rain_mm_h == 0.0;
                let rain_mm_h = if on { 50.0 } else { 0.0 };
                self.hud.toast(if on { "Rain: thunderstorm, 50 mm/h" } else { "Rain stops" });
                self.commit(Change::Dev {
                    // A storm cell overhead hides the sun; it clears when the rain passes.
                    op: DevOp::Weather {
                        cloud_cover: Some(if on { 0.95 } else { 0.0 }),
                        wind_speed: None,
                        wind_dir_deg: None,
                        rain_mm_h: Some(rain_mm_h),
                        stream_l_s: None,
                    },
                })?;
            }
            Control::Stream => {
                // A storm over the mountain front sends a flood down the wash; what reaches the
                // site an hour later is its tail, tens of litres a second and receding.
                let on = self.scene.weather.stream_l_s == 0.0;
                self.hud.toast(if on {
                    "A flood's tail comes down the wash: 30 L/s and dwindling"
                } else {
                    "The stream stops"
                });
                self.commit(Change::Dev {
                    op: DevOp::Weather {
                        cloud_cover: None,
                        wind_speed: None,
                        wind_dir_deg: None,
                        rain_mm_h: None,
                        stream_l_s: Some(if on { 30.0 } else { 0.0 }),
                    },
                })?;
            }
            Control::Scenario(i) => {
                let Some(s) = crate::playtest::scenarios(self.seed).get(i).cloned() else {
                    return Ok(());
                };
                self.hud.toast(format!("Scenario {}: {}", i + 1, s.name));
                let spawn = self.spawn.clone();
                self.scenario(&s, &spawn)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_shows_time_note_and_help() {
        let mut h = Hud::new(true);
        h.toast("Note 3 saved");
        h.note = Some((4, "dusty".into()));
        let l = h.lines(19.5, 10);
        assert_eq!(l[0], "19:30");
        assert!(l.iter().any(|s| s == "NOTE 4: dusty_"));
        assert!(l.iter().any(|s| s == "Note 3 saved"));
        assert!(l.iter().any(|s| s.contains("6  Dawn over the wash")));
        h.help = false;
        h.note = None;
        assert_eq!(h.lines(6.0, 11), vec!["06:00".to_string(), String::new(), "Note 3 saved".to_string()]);
        assert_eq!(h.lines(6.0, 10 + TOAST_FRAMES), vec!["06:00".to_string()]);
        assert!(Hud::new(false).lines(6.0, 0).is_empty());
    }

    #[test]
    fn keys_map_to_controls() {
        assert_eq!(Control::from_key("BracketRight", false), Some(Control::Time(0.5)));
        assert_eq!(Control::from_key("Digit3", false), Some(Control::Scenario(2)));
        assert_eq!(Control::from_key("Digit0", false), None);
        assert_eq!(Control::from_key("KeyW", false), None);
    }
}
