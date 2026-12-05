//! Custom holders: user-defined holders with one or more apertures, in the spirit of FlexColor's
//! custom frames (docs/re/frames-and-holders.md section 3) without its pitfalls:
//!
//! - ids are stable and never reused, so a 3F file's frame number keeps meaning the same frame;
//! - a holder is its own object (deleting an aperture never dissolves it);
//! - one width per aperture (the 848's), in cm.
//!
//! Profiles are plain JSON so they can be shared and kept in version control.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::frames::{FORMAT_GROUPS, FRAMES_848, Frame, format_group};
use crate::{Error, Result};

/// First frame id for custom apertures (FlexColor reserves < 100 for standard frames).
pub const FIRST_CUSTOM_FRAME: i32 = 100;
/// Physical custom holder codes FlexColor accepts (`ValidCustomHolderID`).
pub const CUSTOM_CODES: std::ops::RangeInclusive<u16> = 0x1000..=0x4FFF;
/// Longest scan along the drum for film holders, cm (the "Transmission" frame).
pub const MAX_LENGTH_CM: f32 = 25.0;
/// Margins FlexColor adds around a measured opening: 0.35 cm at each end, 0.2 cm each side.
pub const END_MARGIN_CM: f32 = 0.35;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aperture {
    /// Frame id written into 3F files; unique and never reused.
    pub frame_id: i32,
    pub name: String,
    /// Start along the holder, cm.
    pub y_offset: f32,
    /// Across the drum, cm.
    pub width: f32,
    /// Along the drum, cm.
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HolderProfile {
    pub id: u32,
    pub name: String,
    /// The standard frame whose optics and rules apply (13 "Transmission" allows any width).
    pub base_frame: i32,
    /// Optical code on the physical holder, so automatic detection can pick this profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<u16>,
    /// Format group it is listed under (one of [`FORMAT_GROUPS`]); empty = from the base frame.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    pub apertures: Vec<Aperture>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProfileStore {
    /// High-water marks: ids only ever grow.
    pub next_holder_id: u32,
    pub next_frame_id: i32,
    pub holders: Vec<HolderProfile>,
}

pub fn base_frame(id: i32) -> Option<&'static Frame> {
    FRAMES_848.iter().find(|f| f.id == id)
}

/// Frames whose width a custom frame may change on the 848 (`StrictModel` 0x2da98e, mode 1).
pub fn free_width(model: i32) -> bool {
    matches!(model, 13 | 14 | 15 | 28 | 31 | 44 | 45 | 50 | 61)
}

/// Widest usable field for a base frame, cm.
pub fn max_width(base: &Frame) -> f32 {
    if !free_width(base.model) {
        return base.width_mode1;
    }
    // "Transmission" lists the reflective bed's width; film can't be wider than the widest
    // standard film frame (120x170).
    FRAMES_848
        .iter()
        .filter(|f| !f.reflective && f.category != 4 && f.id != 13)
        .map(|f| f.width_mode1)
        .fold(0.0, f32::max)
}

/// Most sub-frames a frame of height `h` can be split into (`MaxSplitApertures` 0xa61a4).
pub fn max_split(h: f32) -> usize {
    ((h - 2.0 * END_MARGIN_CM) / 1.2).floor().max(0.0) as usize
}

impl HolderProfile {
    /// The format group this holder is listed under.
    pub fn group(&self) -> &'static str {
        FORMAT_GROUPS
            .iter()
            .copied()
            .find(|g| *g == self.category)
            .unwrap_or_else(|| base_frame(self.base_frame).map_or("Other", format_group))
    }

    /// Keeps every aperture inside what the scanner can reach.
    pub fn clamp(&mut self) {
        let Some(base) = base_frame(self.base_frame) else {
            return;
        };
        let maxw = max_width(base);
        for a in &mut self.apertures {
            a.width = if free_width(base.model) {
                a.width.clamp(0.1, maxw)
            } else {
                base.width_mode1
            };
            a.height = a.height.clamp(0.1, MAX_LENGTH_CM);
            a.y_offset = a.y_offset.clamp(0.0, MAX_LENGTH_CM - a.height);
        }
    }

    /// Length of the whole holder: from 0 to the end of the last aperture.
    pub fn length(&self) -> f32 {
        self.apertures
            .iter()
            .map(|a| a.y_offset + a.height)
            .fold(0.0, f32::max)
    }

    /// One frame covering every aperture, for previewing the whole holder. It carries the
    /// first aperture's id.
    pub fn overview_frame(&self) -> Option<Frame> {
        let mut f = *self.frames().first()?;
        let top = self
            .apertures
            .iter()
            .map(|a| a.y_offset)
            .fold(f32::MAX, f32::min);
        f.name = Box::leak(self.name.clone().into_boxed_str());
        f.aux[1] = top;
        f.height = self.length() - top;
        f.width_mode1 = self.apertures.iter().map(|a| a.width).fold(0.0, f32::max);
        f.width_mode0 = f.width_mode1;
        Some(f)
    }

    /// Scanner frames for the apertures. Names are leaked: there are a handful per session.
    pub fn frames(&self) -> Vec<Frame> {
        let Some(base) = base_frame(self.base_frame) else {
            return Vec::new();
        };
        let first = self.apertures.first().map_or(-1, |a| a.frame_id);
        self.apertures
            .iter()
            .map(|a| Frame {
                id: a.frame_id,
                name: Box::leak(format!("{} / {}", self.name, a.name).into_boxed_str()),
                model: base.model,
                holder: first,
                reflective: base.reflective,
                category: base.category,
                aux: [0.0, a.y_offset, 0.0, 0.0],
                width_mode0: a.width,
                width_mode1: a.width,
                height: a.height,
            })
            .collect()
    }
}

impl ProfileStore {
    pub fn load(path: &Path) -> Result<ProfileStore> {
        match std::fs::read(path) {
            Ok(b) => serde_json::from_slice(&b)
                .map_err(|e| Error::Protocol(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ProfileStore::default()),
            Err(e) => Err(Error::Protocol(format!("{}: {e}", path.display()))),
        }
    }

    /// Writes atomically (temp file, then rename).
    pub fn save(&self, path: &Path) -> Result<()> {
        let io = |e: std::io::Error| Error::Protocol(format!("{}: {e}", path.display()));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_vec_pretty(self).map_err(|e| Error::Protocol(e.to_string()))?;
        std::fs::write(&tmp, json).map_err(io)?;
        std::fs::rename(&tmp, path).map_err(io)
    }

    fn alloc_frame(&mut self) -> i32 {
        self.next_frame_id = self.next_frame_id.max(FIRST_CUSTOM_FRAME);
        let id = self.next_frame_id;
        self.next_frame_id += 1;
        id
    }

    /// A new one-aperture holder copied from a standard frame's geometry.
    pub fn create_from(&mut self, base: &Frame, name: &str) -> u32 {
        // Film frames get FlexColor's "Transmission" model so the width can be edited.
        let model = if !base.reflective && base.category == 0 {
            13
        } else {
            base.id
        };
        let id = self.next_holder_id.max(1);
        self.next_holder_id = id + 1;
        let frame_id = self.alloc_frame();
        let mut h = HolderProfile {
            id,
            name: name.trim().to_string(),
            base_frame: model,
            code: None,
            category: format_group(base).to_string(),
            apertures: vec![Aperture {
                frame_id,
                name: "1".into(),
                y_offset: base.aux[1],
                width: base.width_mode1,
                height: base.height,
            }],
        };
        h.clamp();
        self.holders.push(h);
        id
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut HolderProfile> {
        self.holders.iter_mut().find(|h| h.id == id)
    }

    pub fn remove(&mut self, id: u32) {
        self.holders.retain(|h| h.id != id);
    }

    /// Adds an aperture after the last one (same width and height), if it still fits.
    pub fn add_aperture(&mut self, id: u32) -> bool {
        let frame_id = self.next_frame_id.max(FIRST_CUSTOM_FRAME);
        let Some(h) = self.holders.iter_mut().find(|h| h.id == id) else {
            return false;
        };
        let Some(last) = h.apertures.last().cloned() else {
            return false;
        };
        let y = last.y_offset + last.height;
        if y + last.height > MAX_LENGTH_CM {
            return false;
        }
        h.apertures.push(Aperture {
            frame_id,
            name: (h.apertures.len() + 1).to_string(),
            y_offset: y,
            ..last
        });
        self.next_frame_id = frame_id + 1;
        true
    }

    /// Splits one aperture into `n` equal, overlapping sub-frames like FlexColor's Split
    /// (pitch (H - 0.7) / n, each 0.7 cm longer than the pitch).
    pub fn split(&mut self, id: u32, aperture: usize, n: usize) -> bool {
        let Some(a) = self
            .holders
            .iter()
            .find(|h| h.id == id)
            .and_then(|h| h.apertures.get(aperture))
            .cloned()
        else {
            return false;
        };
        if n < 2 || n > max_split(a.height) {
            return false;
        }
        let pitch = (a.height - 2.0 * END_MARGIN_CM) / n as f32;
        let ids: Vec<i32> = (0..n).map(|_| self.alloc_frame()).collect();
        let h = self.get_mut(id).expect("holder exists");
        let parts = ids.into_iter().enumerate().map(|(i, frame_id)| Aperture {
            frame_id,
            name: format!("{}{}", a.name, (b'a' + i as u8) as char),
            y_offset: a.y_offset + i as f32 * pitch,
            width: a.width,
            height: pitch + 2.0 * END_MARGIN_CM,
        });
        h.apertures.splice(aperture..=aperture, parts);
        true
    }

    /// Every custom frame, for the frame list and for 3F frame ids.
    pub fn frames(&self) -> Vec<(u32, Frame)> {
        self.holders
            .iter()
            .flat_map(|h| h.frames().into_iter().map(move |f| (h.id, f)))
            .collect()
    }

    /// The holder profile with this optical code.
    pub fn by_code(&self, code: u16) -> Option<&HolderProfile> {
        self.holders.iter().find(|h| h.code == Some(code))
    }

    /// Imports custom frames and holders from FlexColor's `FlexColor Frame Preferences.xml`.
    /// Returns how many holders were added.
    pub fn import_flexcolor(&mut self, path: &Path) -> Result<usize> {
        let v = plist::Value::from_file(path)
            .map_err(|e| Error::Protocol(format!("{}: {e}", path.display())))?;
        let dict = v
            .as_dictionary()
            .ok_or_else(|| Error::Protocol("not a frame preferences file".into()))?;
        let arr = |k: &str| {
            dict.get(k)
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
        };
        let int = |d: &plist::Dictionary, k: &str| {
            d.get(k).and_then(|v| {
                v.as_signed_integer()
                    .or_else(|| v.as_real().map(|r| r as i64))
            })
        };
        let real = |d: &plist::Dictionary, k: &str| {
            d.get(k)
                .and_then(|v| {
                    v.as_real()
                        .or_else(|| v.as_signed_integer().map(|i| i as f64))
                })
                .unwrap_or(0.0) as f32
        };
        struct Fc {
            id: i64,
            name: String,
            model: i64,
            y: f32,
            w: f32,
            h: f32,
        }
        let frames: Vec<Fc> = arr("Frames")
            .iter()
            .filter_map(|f| f.as_dictionary())
            .filter_map(|d| {
                let id = int(d, "Frame")?;
                (id >= 100).then(|| Fc {
                    id,
                    name: d
                        .get("Name")
                        .and_then(|v| v.as_string())
                        .unwrap_or("Custom")
                        .to_string(),
                    model: int(d, "Model").unwrap_or(13),
                    y: real(d, "YOffset"),
                    w: real(d, "Width8k1m"),
                    h: real(d, "Height"),
                })
            })
            .collect();
        // Holder rows for custom codes, grouped by code: (aperture no, aperture frame).
        let mut groups: std::collections::BTreeMap<i64, Vec<(i64, i64)>> = Default::default();
        for r in arr("Holders").iter().filter_map(|r| r.as_dictionary()) {
            let code = int(r, "HolderID").unwrap_or(0);
            let is_alias = r.get("Alias").and_then(|v| v.as_boolean()).unwrap_or(false);
            if (0x800..=0x4FFF).contains(&code) && !is_alias {
                groups.entry(code).or_default().push((
                    int(r, "ApertureNo").unwrap_or(0),
                    int(r, "Aperture").unwrap_or(-1),
                ));
            }
        }
        let mut used = std::collections::BTreeSet::new();
        let mut added = 0;
        let mut add = |store: &mut ProfileStore, name: &str, code: Option<u16>, members: &[&Fc]| {
            let Some(first) = members.first() else { return };
            let id = store.next_holder_id.max(1);
            store.next_holder_id = id + 1;
            let apertures = members
                .iter()
                .enumerate()
                .map(|(i, f)| Aperture {
                    frame_id: store.alloc_frame(),
                    name: if members.len() == 1 {
                        "1".into()
                    } else {
                        (i + 1).to_string()
                    },
                    y_offset: f.y,
                    width: f.w,
                    height: f.h,
                })
                .collect();
            let mut h = HolderProfile {
                id,
                name: name.to_string(),
                base_frame: first.model as i32,
                code,
                category: String::new(),
                apertures,
            };
            h.clamp();
            store.holders.push(h);
            added += 1;
        };
        for (code, mut rows) in groups {
            rows.sort();
            let overview = rows
                .iter()
                .find(|r| r.0 == 0)
                .and_then(|r| frames.iter().find(|f| f.id == r.1));
            let members: Vec<&Fc> = rows
                .iter()
                .filter(|r| r.0 > 0)
                .filter_map(|r| frames.iter().find(|f| f.id == r.1))
                .collect();
            if members.is_empty() {
                continue;
            }
            for m in &members {
                used.insert(m.id);
            }
            if let Some(o) = overview {
                used.insert(o.id);
            }
            let name = overview.map_or_else(|| members[0].name.clone(), |o| o.name.clone());
            let physical = u16::try_from(code)
                .ok()
                .filter(|c| CUSTOM_CODES.contains(c));
            add(self, &name, physical, &members);
        }
        for f in frames.iter().filter(|f| !used.contains(&f.id)) {
            add(self, &f.name, None, &[f]);
        }
        Ok(added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn six() -> &'static Frame {
        base_frame(1).unwrap()
    }

    #[test]
    fn ids_are_never_reused() {
        let mut s = ProfileStore::default();
        let a = s.create_from(six(), "A");
        let fa = s.holders[0].apertures[0].frame_id;
        s.remove(a);
        let b = s.create_from(six(), "B");
        assert_ne!(a, b);
        assert_ne!(fa, s.holders[0].apertures[0].frame_id);
        // A 6x6-based holder is listed under medium format even though its base is Transmission.
        assert_eq!(s.holders[0].group(), "Medium format");
        assert!(fa >= FIRST_CUSTOM_FRAME);
    }

    #[test]
    fn split_matches_flexcolor() {
        let mut s = ProfileStore::default();
        let id = s.create_from(base_frame(34).unwrap(), "6x17 strip"); // 60x170, 17.7 cm
        let h = s.holders[0].apertures[0].height;
        assert!(s.split(id, 0, 3));
        let ap = &s.holders[0].apertures;
        assert_eq!(ap.len(), 3);
        let pitch = (h - 0.7) / 3.0;
        assert!((ap[1].y_offset - ap[0].y_offset - pitch).abs() < 1e-4);
        assert!((ap[0].height - (pitch + 0.7)).abs() < 1e-4);
        assert!(!s.split(id, 0, 50));
    }

    #[test]
    fn strict_bases_keep_their_width() {
        let mut s = ProfileStore::default();
        let id = s.create_from(base_frame(31).unwrap(), "slides"); // 35 mm slide, free width
        let h = s.get_mut(id).unwrap();
        h.apertures[0].width = 3.0;
        h.clamp();
        assert_eq!(h.apertures[0].width, 3.0);
        let id = s.create_from(base_frame(4).unwrap(), "A4 copy"); // reflective, strict
        let h = s.get_mut(id).unwrap();
        h.apertures[0].width = 3.0;
        h.clamp();
        assert_eq!(h.apertures[0].width, base_frame(4).unwrap().width_mode1);
    }

    #[test]
    fn imports_flexcolor_preferences() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Frames</key><array>
 <dict><key>Frame</key><integer>1</integer><key>Name</key><string>60x60</string></dict>
 <dict><key>Frame</key><integer>100</integer><key>Name</key><string>Pano</string><key>Model</key><integer>13</integer>
  <key>YOffset</key><real>0.5</real><key>Width8k1m</key><real>6.0</real><key>Height</key><real>17.0</real></dict>
 <dict><key>Frame</key><integer>101</integer><key>Name</key><string>Dual</string><key>Model</key><integer>13</integer>
  <key>YOffset</key><real>0</real><key>Width8k1m</key><real>6.0</real><key>Height</key><real>14.0</real></dict>
 <dict><key>Frame</key><integer>102</integer><key>Name</key><string>Dual1</string><key>Model</key><integer>13</integer>
  <key>YOffset</key><real>0</real><key>Width8k1m</key><real>6.0</real><key>Height</key><real>7.0</real></dict>
 <dict><key>Frame</key><integer>103</integer><key>Name</key><string>Dual2</string><key>Model</key><integer>13</integer>
  <key>YOffset</key><real>7.0</real><key>Width8k1m</key><real>6.0</real><key>Height</key><real>7.0</real></dict>
</array>
<key>Holders</key><array>
 <dict><key>HolderID</key><integer>4660</integer><key>ApertureNo</key><integer>0</integer><key>Aperture</key><integer>101</integer></dict>
 <dict><key>HolderID</key><integer>4660</integer><key>ApertureNo</key><integer>1</integer><key>Aperture</key><integer>102</integer></dict>
 <dict><key>HolderID</key><integer>4660</integer><key>ApertureNo</key><integer>2</integer><key>Aperture</key><integer>103</integer></dict>
 <dict><key>HolderID</key><integer>30218</integer><key>ApertureNo</key><integer>1</integer><key>Aperture</key><integer>1</integer></dict>
</array></dict></plist>"#;
        let dir = std::env::temp_dir().join(format!("profiles-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("FlexColor Frame Preferences.xml");
        std::fs::write(&p, xml).unwrap();
        let mut s = ProfileStore::default();
        assert_eq!(s.import_flexcolor(&p).unwrap(), 2);
        let dual = s.holders.iter().find(|h| h.name == "Dual").unwrap();
        assert_eq!(dual.code, Some(0x1234));
        assert_eq!(dual.apertures.len(), 2);
        assert_eq!(dual.apertures[1].y_offset, 7.0);
        let pano = s.holders.iter().find(|h| h.name == "Pano").unwrap();
        assert_eq!(pano.code, None);
        assert_eq!(pano.apertures[0].height, 17.0);
        // Round trip through JSON.
        let j = dir.join("holders.json");
        s.save(&j).unwrap();
        assert_eq!(ProfileStore::load(&j).unwrap(), s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
