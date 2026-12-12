//! `lingerctl notes [session]`: the T4 batch view. Reads a session's playtest notes and log and
//! writes `batch.md` and `batch.html` into the session folder, with the notes grouped by place
//! (notes within PLACE_RADIUS_M of each other) and by theme (#tags plus keywords in the text).
//! It works on files only, so it runs after the game has closed.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::Value;

pub const PLACE_RADIUS_M: f64 = 15.0;

/// Theme, then the words (and tags) that put a note in it. Matching is on word starts, lower case.
pub const THEMES: &[(&str, &[&str])] = &[
    (
        "light and dark",
        &[
            "light", "dark", "bright", "dim", "shadow", "sun", "lamp", "exposure", "glare", "night", "dusk", "dawn",
            "black", "glow",
        ],
    ),
    (
        "image artefacts",
        &[
            "shimmer", "flicker", "grain", "noise", "noisy", "alias", "jagged", "pop", "seam", "smear", "ghost",
            "banding",
        ],
    ),
    ("sky", &["sky", "cloud", "star", "moon", "horizon", "haze", "twilight"]),
    (
        "ground and rock",
        &["sand", "rock", "stone", "gravel", "ground", "dust", "clay", "pebble", "boulder", "dirt", "dig"],
    ),
    ("plants and wind", &["plant", "shrub", "bush", "wind", "leaf", "leaves", "grass", "branch", "sway"]),
    ("sound", &["sound", "hear", "quiet", "loud", "silence", "audio", "footstep", "crunch"]),
    ("moving and looking", &["walk", "speed", "slow", "fast", "camera", "looking", "feet", "height", "fov", "stride"]),
    ("performance", &["stutter", "lag", "fps", "hitch", "freeze", "frame"]),
    (
        "scale and place",
        &["scale", "size", "small", "big", "tiny", "huge", "empty", "real", "fake", "place", "distance"],
    ),
];

pub struct Note {
    pub v: Value,
    pub id: u64,
    pub x: f64,
    pub z: f64,
    pub themes: Vec<String>,
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

pub fn themes_for(text: &str, tags: &[String]) -> Vec<String> {
    let ws = words(text);
    let mut out: Vec<String> = THEMES
        .iter()
        .filter(|(_, keys)| keys.iter().any(|k| ws.iter().chain(tags).any(|w| w.starts_with(k))))
        .map(|(name, _)| name.to_string())
        .collect();
    // A tag that names no theme becomes its own theme.
    for t in tags {
        if !THEMES.iter().any(|(_, keys)| keys.iter().any(|k| t.starts_with(k))) {
            out.push(format!("#{t}"));
        }
    }
    if out.is_empty() {
        out.push("other".into());
    }
    out
}

/// Greedy clustering in note order: a note joins the first place whose centre is within the radius.
pub fn places(notes: &[Note]) -> Vec<(f64, f64, Vec<usize>)> {
    let mut ps: Vec<(f64, f64, Vec<usize>)> = Vec::new();
    for (i, n) in notes.iter().enumerate() {
        match ps.iter_mut().find(|p| ((p.0 - n.x).powi(2) + (p.1 - n.z).powi(2)).sqrt() <= PLACE_RADIUS_M) {
            Some(p) => {
                p.2.push(i);
                let k = p.2.len() as f64;
                p.0 += (n.x - p.0) / k;
                p.1 += (n.z - p.1) / k;
            }
            None => ps.push((n.x, n.z, vec![i])),
        }
    }
    ps
}

fn place_name(i: usize) -> String {
    let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    if i < 26 { format!("Place {}", letters[i] as char) } else { format!("Place {}", i + 1) }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn hhmm(hour: f64) -> String {
    let m = (hour * 60.0).round() as i64;
    format!("{:02}:{:02}", m / 60 % 24, m % 60)
}

pub fn latest_session(root: &Path) -> Result<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .with_context(|| format!("reading {}", root.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("notes.jsonl").exists())
        .collect();
    dirs.sort();
    dirs.pop().context("no session with notes in sessions/")
}

pub fn build(session: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(session.join("notes.jsonl"))
        .with_context(|| format!("no notes in {}", session.display()))?;
    let mut notes = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let v: Value = serde_json::from_str(line)?;
        let tags: Vec<String> =
            v["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
        let themes = themes_for(v["text"].as_str().unwrap_or(""), &tags);
        let pos = &v["camera"]["pos"];
        notes.push(Note {
            id: v["id"].as_u64().unwrap_or(0),
            x: pos[0].as_f64().unwrap_or(0.0),
            z: pos[2].as_f64().unwrap_or(0.0),
            themes,
            v,
        });
    }
    if notes.is_empty() {
        bail!("the session has no notes");
    }

    // Path, requests and changes from the session log.
    let mut path: Vec<(f64, f64)> = Vec::new();
    let mut requests: BTreeMap<String, usize> = BTreeMap::new();
    let mut changes = 0usize;
    let mut frames = 0u64;
    if let Ok(log) = std::fs::read_to_string(session.join("log.jsonl")) {
        for line in log.lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            if let Some(p) = v.get("path") {
                path.push((p["pos"][0].as_f64().unwrap_or(0.0), p["pos"][2].as_f64().unwrap_or(0.0)));
            } else if let Some(r) = v.get("request") {
                *requests.entry(r["method"].as_str().unwrap_or("?").to_string()).or_default() += 1;
            } else if v.get("c").is_some() {
                changes += 1;
            } else if let Some(e) = v.get("end") {
                frames = e["frames"].as_u64().unwrap_or(0);
            }
        }
    }
    let walked: f64 = path.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).sum();

    let places = places(&notes);
    let mut place_of = vec![0usize; notes.len()];
    for (pi, p) in places.iter().enumerate() {
        for &i in &p.2 {
            place_of[i] = pi;
        }
    }
    let mut by_theme: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, n) in notes.iter().enumerate() {
        for t in &n.themes {
            by_theme.entry(t.clone()).or_default().push(i);
        }
    }
    let mut themes: Vec<(String, Vec<usize>)> = by_theme.into_iter().collect();
    themes.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));

    let session_name = session.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let minutes = frames as f64 / 3600.0;

    // --- Markdown, for reading in a thread or by Claude ---
    let mut md = String::new();
    writeln!(md, "# Playtest notes: {session_name}\n")?;
    writeln!(
        md,
        "{} notes at {} places. About {:.0} m walked in {:.1} minutes; {} logged changes (inputs included); {} live requests.\n",
        notes.len(),
        places.len(),
        walked,
        minutes,
        changes,
        requests.values().sum::<usize>()
    )?;
    writeln!(md, "## By theme\n")?;
    for (t, idx) in &themes {
        writeln!(md, "### {t} ({})\n", idx.len())?;
        for &i in idx {
            let n = &notes[i];
            writeln!(
                md,
                "- **#{}** {} ({}, {}, frame {}): {}",
                n.id,
                place_name(place_of[i]),
                hhmm(n.v["hour"].as_f64().unwrap_or(0.0)),
                n.v["source"].as_str().unwrap_or(""),
                n.v["frame"],
                n.v["text"].as_str().filter(|t| !t.is_empty()).unwrap_or("(no text)")
            )?;
        }
        writeln!(md)?;
    }
    writeln!(md, "## By place\n")?;
    for (pi, p) in places.iter().enumerate() {
        let ids: Vec<String> = p.2.iter().map(|&i| format!("#{}", notes[i].id)).collect();
        writeln!(md, "- **{}** at x {:.1}, z {:.1}: {}", place_name(pi), p.0, p.1, ids.join(", "))?;
    }
    writeln!(md, "\n## Notes\n")?;
    for (i, n) in notes.iter().enumerate() {
        let c = &n.v["camera"];
        writeln!(md, "### #{} {}\n", n.id, n.v["text"].as_str().filter(|t| !t.is_empty()).unwrap_or("(no text)"))?;
        writeln!(
            md,
            "{} · day {} {} · sun {}° ({} lux) · eye {:.3} cd/m² · pos [{:.2}, {:.2}, {:.2}] yaw {:.1}° pitch {:.1}° · frame {} · themes: {}\n",
            place_name(place_of[i]),
            n.v["day"].as_f64().unwrap_or(0.0),
            hhmm(n.v["hour"].as_f64().unwrap_or(0.0)),
            n.v["sun_elevation_deg"],
            n.v["sun_lux"],
            n.v["eye_adapted_cd_m2"].as_f64().unwrap_or(0.0),
            c["pos"][0].as_f64().unwrap_or(0.0),
            c["pos"][1].as_f64().unwrap_or(0.0),
            c["pos"][2].as_f64().unwrap_or(0.0),
            c["yaw"].as_f64().unwrap_or(0.0).to_degrees(),
            c["pitch"].as_f64().unwrap_or(0.0).to_degrees(),
            n.v["frame"],
            n.themes.join(", ")
        )?;
        writeln!(md, "![still](<{}>)\n", n.v["still"].as_str().unwrap_or(""))?;
    }
    if !requests.is_empty() {
        writeln!(md, "## Live requests\n")?;
        for (m, k) in &requests {
            writeln!(md, "- {m}: {k}")?;
        }
    }
    std::fs::write(session.join("batch.md"), &md)?;

    // --- HTML, for looking at ---
    let mut h = String::new();
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Playtest notes</title><style>\
        body{font:15px/1.45 system-ui,sans-serif;margin:24px auto;max-width:1100px;padding:0 16px;color:#222;background:#faf8f4}\
        h1{font-weight:600}h2{margin-top:36px;border-bottom:1px solid #ddd}\
        .card{display:flex;gap:14px;background:#fff;border:1px solid #e3ded4;border-radius:8px;padding:10px;margin:10px 0}\
        .card img.still{width:340px;border-radius:4px}.meta{color:#666;font-size:13px}\
        .strip img{width:104px;margin-right:3px;border-radius:2px}.tag{background:#eee6d6;border-radius:10px;padding:1px 8px;font-size:12px;margin-right:4px}\
        .theme a{margin-right:8px}svg{background:#fff;border:1px solid #e3ded4;border-radius:8px}</style></head><body>");
    write!(h, "<h1>Playtest notes</h1><p class=\"meta\">Session {}</p>", esc(&session_name))?;
    write!(
        h,
        "<p>{} notes at {} places. About {:.0} m walked in {:.1} minutes; {} logged changes (inputs included); {} live requests.</p>",
        notes.len(),
        places.len(),
        walked,
        minutes,
        changes,
        requests.values().sum::<usize>()
    )?;

    // Map of the path and notes, x to the right, z down (south).
    let pts: Vec<(f64, f64)> = path.iter().copied().chain(notes.iter().map(|n| (n.x, n.z))).collect();
    let (mut x0, mut x1, mut z0, mut z1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for &(x, z) in &pts {
        x0 = x0.min(x);
        x1 = x1.max(x);
        z0 = z0.min(z);
        z1 = z1.max(z);
    }
    let span = (x1 - x0).max(z1 - z0).max(10.0);
    let (cx, cz) = ((x0 + x1) / 2.0, (z0 + z1) / 2.0);
    let map = |x: f64, z: f64| (300.0 + (x - cx) / span * 540.0, 300.0 + (z - cz) / span * 540.0);
    h.push_str("<h2>Map</h2><svg width=\"600\" height=\"600\" viewBox=\"0 0 600 600\">");
    if path.len() > 1 {
        let d: Vec<String> = path.iter().map(|&(x, z)| map(x, z)).map(|(a, b)| format!("{a:.1},{b:.1}")).collect();
        write!(h, "<polyline points=\"{}\" fill=\"none\" stroke=\"#b9a888\" stroke-width=\"2\"/>", d.join(" "))?;
    }
    for (pi, p) in places.iter().enumerate() {
        let (a, b) = map(p.0, p.1);
        let r = PLACE_RADIUS_M / span * 540.0;
        write!(
            h,
            "<circle cx=\"{a:.1}\" cy=\"{b:.1}\" r=\"{r:.1}\" fill=\"#e9dcc2\" opacity=\"0.5\"/><text x=\"{:.1}\" y=\"{:.1}\" font-size=\"12\" fill=\"#8a7650\" text-anchor=\"middle\">{}</text>",
            a,
            b - 12.0,
            place_name(pi)
        )?;
    }
    for n in &notes {
        let (a, b) = map(n.x, n.z);
        write!(
            h,
            "<a href=\"#n{id}\"><circle cx=\"{a:.1}\" cy=\"{b:.1}\" r=\"7\" fill=\"#c2562f\"/><text x=\"{a:.1}\" y=\"{:.1}\" font-size=\"9\" fill=\"#fff\" text-anchor=\"middle\">{id}</text></a>",
            b + 3.0,
            id = n.id
        )?;
    }
    write!(h, "<text x=\"10\" y=\"590\" font-size=\"11\" fill=\"#888\">{span:.0} m across · north up</text></svg>")?;

    h.push_str("<h2>Themes</h2>");
    for (t, idx) in &themes {
        let links: Vec<String> = idx.iter().map(|&i| format!("<a href=\"#n{0}\">#{0}</a>", notes[i].id)).collect();
        write!(h, "<p class=\"theme\"><b>{}</b> ({}): {}</p>", esc(t), idx.len(), links.join(" "))?;
    }
    h.push_str("<h2>Places</h2>");
    for (pi, p) in places.iter().enumerate() {
        let links: Vec<String> = p.2.iter().map(|&i| format!("<a href=\"#n{0}\">#{0}</a>", notes[i].id)).collect();
        write!(h, "<p><b>{}</b> at x {:.1}, z {:.1}: {}</p>", place_name(pi), p.0, p.1, links.join(" "))?;
    }
    h.push_str("<h2>Notes</h2>");
    for (i, n) in notes.iter().enumerate() {
        let c = &n.v["camera"];
        let clip: Vec<&str> = n.v["clip"].as_array().into_iter().flatten().filter_map(|s| s.as_str()).collect();
        let strip: String = [0, clip.len() / 2, clip.len().saturating_sub(1)]
            .iter()
            .filter_map(|&k| clip.get(k))
            .map(|s| format!("<img src=\"{}\" loading=\"lazy\">", esc(s)))
            .collect();
        let tags: String = n.themes.iter().map(|t| format!("<span class=\"tag\">{}</span>", esc(t))).collect();
        write!(
            h,
            "<div class=\"card\" id=\"n{id}\"><a href=\"{still}\"><img class=\"still\" src=\"{still}\" loading=\"lazy\"></a><div>\
             <div><b>#{id}</b> {text}</div><div class=\"meta\">{place} · day {day} {time} · sun {sun}° ({lux} lux) · eye {eye:.3} cd/m²<br>\
             pos [{x:.2}, {y:.2}, {z:.2}] · yaw {yaw:.1}° · pitch {pitch:.1}° · frame {frame} · {src}</div>\
             <div style=\"margin:6px 0\">{tags}</div><div class=\"strip\">{strip}</div></div></div>",
            id = n.id,
            still = esc(n.v["still"].as_str().unwrap_or("")),
            text = esc(n.v["text"].as_str().filter(|t| !t.is_empty()).unwrap_or("(no text)")),
            place = place_name(place_of[i]),
            day = n.v["day"].as_f64().unwrap_or(0.0),
            time = hhmm(n.v["hour"].as_f64().unwrap_or(0.0)),
            sun = n.v["sun_elevation_deg"],
            lux = n.v["sun_lux"],
            eye = n.v["eye_adapted_cd_m2"].as_f64().unwrap_or(0.0),
            x = c["pos"][0].as_f64().unwrap_or(0.0),
            y = c["pos"][1].as_f64().unwrap_or(0.0),
            z = c["pos"][2].as_f64().unwrap_or(0.0),
            yaw = c["yaw"].as_f64().unwrap_or(0.0).to_degrees(),
            pitch = c["pitch"].as_f64().unwrap_or(0.0).to_degrees(),
            frame = n.v["frame"],
            src = n.v["source"].as_str().unwrap_or(""),
        )?;
    }
    h.push_str("</body></html>");
    std::fs::write(session.join("batch.html"), &h)?;

    Ok(serde_json::json!({
        "session": session.display().to_string(),
        "notes": notes.len(), "places": places.len(),
        "themes": themes.iter().map(|(t, i)| (t.clone(), i.len())).collect::<BTreeMap<_, _>>(),
        "walked_m": walked.round(), "minutes": (minutes * 10.0).round() / 10.0,
        "batch_md": session.join("batch.md").display().to_string(),
        "batch_html": session.join("batch.html").display().to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn themes_come_from_words_and_tags() {
        assert_eq!(
            themes_for("The shadow under the rock is too bright", &[]),
            vec!["light and dark", "ground and rock"]
        );
        assert_eq!(themes_for("hmm", &["sky".into()]), vec!["sky"]);
        assert_eq!(themes_for("hmm", &["todo".into()]), vec!["#todo"]);
        assert_eq!(themes_for("hmm", &[]), vec!["other"]);
    }

    #[test]
    fn nearby_notes_share_a_place() {
        let n = |x: f64, z: f64| Note { v: json!({}), id: 0, x, z, themes: vec![] };
        let ps = places(&[n(0.0, 0.0), n(5.0, 0.0), n(40.0, 0.0), n(2.0, 3.0)]);
        assert_eq!(ps.len(), 2);
        assert_eq!(ps[0].2, vec![0, 1, 3]);
        assert_eq!(ps[1].2, vec![2]);
    }
}
