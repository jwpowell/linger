//! T4 playtest notes. One key (N in the window) or `note.add` on the live link takes a note: where
//! the player stands and looks, planet time, frame, the sun and the eye state, a still, and a
//! three-second clip, then the text the player types (#words become tags). Notes go to
//! `<session>/notes.jsonl`, with images under `<session>/notes/<id>/`, and into the session log.
//! `lingerctl notes <session>` turns them into a batch grouped by place and theme.
//!
//! Notes are observations: they never change the world, so replay ignores them. Their captures are
//! ordinary frame captures, so replay does verify those frames.

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::engine::{Engine, round2};
use crate::player::Camera;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Note {
    pub id: u32,
    pub source: String,
    pub frame: u64,
    pub tick: u64,
    pub planet_time_s: f64,
    pub day: f64,
    pub hour: f64,
    pub camera: Camera,
    pub sun_elevation_deg: Option<f64>,
    pub sun_lux: Option<f64>,
    pub eye_adapted_cd_m2: f32,
    pub overlay_entries: usize,
    pub text: String,
    pub tags: Vec<String>,
    /// Paths relative to the session folder.
    pub still: String,
    pub clip: Vec<String>,
}

/// `#word` tags in note text, lower-cased, without the `#`.
pub fn tags_in(text: &str) -> Vec<String> {
    let mut tags: Vec<String> = text
        .split_whitespace()
        .filter_map(|w| w.strip_prefix('#'))
        .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_').to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    tags.sort();
    tags.dedup();
    tags
}

pub const CLIP_FRAMES: u64 = 30;
pub const CLIP_EVERY: u64 = 6;

impl Engine {
    /// Where notes are written: the session folder, or a captures folder when not logging.
    fn notes_root(&self) -> PathBuf {
        match &self.log {
            Some(l) => l.dir.clone(),
            None => self.opts.captures_dir.join("nosession"),
        }
    }

    /// Take the snapshot part of a note now. The text comes later with `note_finish`.
    pub fn note_begin(&mut self, source: &str) -> Result<u32> {
        let id = self.next_note;
        self.next_note += 1;
        let root = self.notes_root();
        let rel = format!("notes/{id:03}");
        let dir = root.join(&rel);
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let still = format!("{rel}/still.png");
        self.handle_capture("frame", &json!({"path": root.join(&still), "scale": 0.5}))?;
        self.handle_capture(
            "clip",
            &json!({"frames": CLIP_FRAMES, "every": CLIP_EVERY, "scale": 0.25, "dir": dir.join("clip")}),
        )?;
        let clip = (0..CLIP_FRAMES).map(|i| format!("{rel}/clip/{i:04}.png")).collect();
        let pt = self.planet_time();
        let day = (pt / 86400.0).floor();
        let sky = self.last_sky;
        let note = Note {
            id,
            source: source.into(),
            frame: self.frame_index(),
            tick: self.tick,
            planet_time_s: pt,
            day: day + 1.0,
            hour: round2((pt - day * 86400.0) / 3600.0),
            camera: self.camera.clone(),
            sun_elevation_deg: sky.map(|s| round2(s.sun_elevation_deg)),
            sun_lux: sky.map(|s| s.sun_lux.round()),
            eye_adapted_cd_m2: self.eye[0],
            overlay_entries: self.scene.overlay.len(),
            text: String::new(),
            tags: Vec::new(),
            still,
            clip,
        };
        self.notes_open.insert(id, note);
        Ok(id)
    }

    /// Attach the text (and extra tags) and write the note out.
    pub fn note_finish(&mut self, id: u32, text: &str, extra_tags: &[String]) -> Result<Value> {
        let mut note = self.notes_open.remove(&id).with_context(|| format!("no open note {id}"))?;
        note.text = text.trim().to_string();
        let mut tags = tags_in(&note.text);
        tags.extend(extra_tags.iter().map(|t| t.trim_start_matches('#').to_lowercase()));
        tags.sort();
        tags.dedup();
        note.tags = tags;
        let v = serde_json::to_value(&note)?;
        let path = self.notes_root().join("notes.jsonl");
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
        writeln!(f, "{}", serde_json::to_string(&v)?)?;
        if let Some(log) = &mut self.log {
            log.note(note.frame, json!({"playtest_note": v}))?;
        }
        self.notes.push(note);
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_found_and_cleaned() {
        assert_eq!(tags_in("too bright #Light, and #sand! #light"), vec!["light", "sand"]);
        assert!(tags_in("no tags # here").is_empty());
    }
}
