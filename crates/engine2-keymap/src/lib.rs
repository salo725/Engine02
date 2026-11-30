//! Engine02 key mapping engine.
//!
//! Translates host keyboard/mouse gestures into guest touch actions
//! (tap / swipe / android keyevent), the same way the big lightweight
//! emulators (LDPlayer, BlueStacks, MuMu) ship per-game keymap templates.
//!
//! Triggers are simple strings: `KeyW`, `Mouse0` (left), `Mouse2` (right),
//! `Enter`, `Left` ... Actions target a 1280x720 guest canvas by default and
//! are applied through the ADB bridge.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// A guest-side action a mapping can trigger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Action {
    /// Single tap at guest coordinates.
    Tap { x: i32, y: i32 },
    /// Swipe gesture; `relative` swipes are recomputed around the last host
    /// mouse position (used for camera/look control with the mouse).
    Swipe {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        dur_ms: u32,
        #[serde(default)]
        relative: bool,
    },
    /// Raw Android keyevent code (e.g. 4 = BACK, 25 = VOLUME_DOWN).
    Key { keycode: i32 },
}

/// One trigger -> action mapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    pub id: String,
    /// Trigger name: "KeyW", "Mouse0", "Enter", ...
    pub trigger: String,
    pub action: Action,
    #[serde(default)]
    pub note: String,
}

/// A named profile (per-game template).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub mappings: Vec<Mapping>,
}

impl Profile {
    pub fn resolve(&self, trigger: &str) -> Vec<Mapping> {
        self.mappings
            .iter()
            .filter(|m| m.trigger.eq_ignore_ascii_case(trigger))
            .cloned()
            .collect()
    }

    /// Make coordinates safe for the guest canvas.
    pub fn clamp_actions(&mut self, width: i32, height: i32) {
        for m in &mut self.mappings {
            match &mut m.action {
                Action::Tap { x, y } => {
                    let (xv, yv) = (*x, *y);
                    *x = xv.clamp(0, width - 1);
                    *y = yv.clamp(0, height - 1);
                }
                Action::Swipe { x1, y1, x2, y2, .. } => {
                    let (a, b, c, d) = (*x1, *y1, *x2, *y2);
                    *x1 = a.clamp(0, width - 1);
                    *y1 = b.clamp(0, height - 1);
                    *x2 = c.clamp(0, width - 1);
                    *y2 = d.clamp(0, height - 1);
                }
                Action::Key { .. } => {}
            }
        }
    }
}

/// Starter templates for a 1280x720 guest screen.
/// Coordinates are sensible defaults; users adjust them in the Keymap tab.
pub fn builtin_profiles() -> Vec<Profile> {
    vec![generic_shooter(), generic_moba()]
}

fn generic_shooter() -> Profile {
    Profile {
        name: "Generic Shooter (1280x720)".into(),
        mappings: vec![
            map(
                "w-1",
                "KeyW",
                Action::Swipe {
                    x1: 140,
                    y1: 520,
                    x2: 140,
                    y2: 460,
                    dur_ms: 110,
                    relative: false,
                },
                "move forward (joystick up)",
            ),
            map(
                "s-1",
                "KeyS",
                Action::Swipe {
                    x1: 140,
                    y1: 520,
                    x2: 140,
                    y2: 580,
                    dur_ms: 110,
                    relative: false,
                },
                "move back",
            ),
            map(
                "a-1",
                "KeyA",
                Action::Swipe {
                    x1: 140,
                    y1: 520,
                    x2: 80,
                    y2: 520,
                    dur_ms: 110,
                    relative: false,
                },
                "move left",
            ),
            map(
                "d-1",
                "KeyD",
                Action::Swipe {
                    x1: 140,
                    y1: 520,
                    x2: 200,
                    y2: 520,
                    dur_ms: 110,
                    relative: false,
                },
                "move right",
            ),
            map("m0-1", "Mouse0", Action::Tap { x: 640, y: 500 }, "fire"),
            map(
                "m2-1",
                "Mouse2",
                Action::Swipe {
                    x1: 960,
                    y1: 360,
                    x2: 900,
                    y2: 360,
                    dur_ms: 90,
                    relative: true,
                },
                "aim/look with mouse",
            ),
            map(
                "sp-1",
                "Space",
                Action::Tap { x: 640, y: 640 },
                "jump/confirm",
            ),
            map("r-1", "KeyR", Action::Tap { x: 1140, y: 600 }, "reload"),
            map("e-1", "Escape", Action::Key { keycode: 4 }, "BACK button"),
        ],
    }
}

fn generic_moba() -> Profile {
    Profile {
        name: "Generic MOBA (1280x720)".into(),
        mappings: vec![
            map("q-1", "KeyQ", Action::Tap { x: 1050, y: 430 }, "skill 1"),
            map("w-1", "KeyW", Action::Tap { x: 1120, y: 430 }, "skill 2"),
            map("e-1", "KeyE", Action::Tap { x: 1180, y: 430 }, "skill 3"),
            map("r-1", "KeyR", Action::Tap { x: 1230, y: 520 }, "ultimate"),
            map("b-1", "KeyB", Action::Tap { x: 1180, y: 640 }, "recall"),
            map(
                "m0-1",
                "Mouse0",
                Action::Tap { x: 640, y: 360 },
                "move/attack",
            ),
            map("e-1", "Escape", Action::Key { keycode: 4 }, "BACK button"),
        ],
    }
}

fn map(id: &str, trigger: &str, action: Action, note: &str) -> Mapping {
    Mapping {
        id: id.into(),
        trigger: trigger.into(),
        action,
        note: note.into(),
    }
}

/// Render an action into ADB shell commands. `host_dx`/`host_dy` carry the
/// relative mouse delta already scaled into guest pixels for relative swipes.
pub fn action_to_adb(action: &Action, host_dx: i32, host_dy: i32) -> Vec<String> {
    match action {
        Action::Tap { x, y } => vec![format!("input tap {x} {y}")],
        Action::Swipe {
            x1,
            y1,
            x2,
            y2,
            dur_ms,
            relative,
        } => {
            if *relative {
                // Anchor-based: (x1, y1) is the fixed anchor; the host mouse
                // delta becomes the target. This yields smooth camera-look
                // control when called repeatedly while the mouse is held.
                let nx2 = x1 + host_dx;
                let ny2 = y1 + host_dy;
                vec![format!("input swipe {x1} {y1} {nx2} {ny2} {dur_ms}")]
            } else {
                vec![format!("input swipe {x1} {y1} {x2} {y2} {dur_ms}")]
            }
        }
        Action::Key { keycode } => vec![format!("input keyevent {keycode}")],
    }
}

/// Save a profile as JSON into the profiles directory.
pub fn save_profile(profile: &Profile, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let safe: String = profile
        .name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = dir.join(format!("{safe}.json"));
    let json = serde_json::to_string_pretty(profile)?;
    std::fs::write(path, json)?;
    Ok(())
}

/// Load every JSON profile from the profiles directory (best effort).
pub fn load_profiles(dir: &Path) -> Vec<Profile> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "json").unwrap_or(false) {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    if let Ok(p) = serde_json::from_str::<Profile>(&text) {
                        out.push(p);
                    }
                }
            }
        }
    }
    out
}

/// Load a profile from a path, with a helpful error.
pub fn load_profile(path: &Path) -> Result<Profile> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading profile {}", path.display()))?;
    let p: Profile = serde_json::from_str(&text).context("parsing profile JSON")?;
    if p.name.is_empty() {
        bail!("profile has no name");
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_resolve() {
        let profiles = builtin_profiles();
        assert!(profiles.len() >= 2);
        let shooter = &profiles[0];
        assert!(!shooter.resolve("KeyW").is_empty());
        assert!(!shooter.resolve("keyw").is_empty(), "case-insensitive");
        assert!(shooter
            .resolve("Mouse0")
            .iter()
            .all(|m| matches!(m.action, Action::Tap { .. })));
    }

    #[test]
    fn relative_swipe_is_anchor_based() {
        let a = Action::Swipe {
            x1: 960,
            y1: 360,
            x2: 1020,
            y2: 360,
            dur_ms: 80,
            relative: true,
        };
        let cmds = action_to_adb(&a, -30, 10);
        assert_eq!(cmds, vec!["input swipe 960 360 930 370 80".to_string()]);
    }

    #[test]
    fn absolute_swipe_ignores_delta() {
        let a = Action::Swipe {
            x1: 100,
            y1: 100,
            x2: 160,
            y2: 100,
            dur_ms: 90,
            relative: false,
        };
        let cmds = action_to_adb(&a, 500, 500);
        assert!(cmds[0].contains("input swipe 100 100 160 100 90"));
    }

    #[test]
    fn clamp_keeps_coords_on_canvas() {
        let mut p = generic_shooter();
        p.mappings
            .push(map("x", "KeyX", Action::Tap { x: 9999, y: -5 }, ""));
        p.clamp_actions(1280, 720);
        match &p.mappings.last().unwrap().action {
            Action::Tap { x, y } => {
                assert_eq!(*x, 1279);
                assert_eq!(*y, 0);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn profile_json_roundtrip() {
        let p = generic_shooter();
        let json = serde_json::to_string(&p).unwrap();
        let back: Profile = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }
}
