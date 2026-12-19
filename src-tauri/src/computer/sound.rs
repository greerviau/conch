//! The volume of what the Mac plays.

use serde_json::Value;

/// The sound of the output that macOS uses.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sound {
    /// From 0 to 1, or nothing when only the device itself can change it.
    pub level: Option<f64>,
    /// Nothing when it cannot be muted.
    pub muted: Option<bool>,
}
impl Sound {
    /// What `action` changes, with nothing for what it leaves alone, or why it cannot.
    pub fn after(&self, action: &Value) -> Result<Self, String> {
        let part = |name: &str| action[name].as_f64().map(|percent| percent / 100.0);
        let (to, by, mute) = (part("to"), part("by"), action["mute"].as_bool());
        if to.or(by).is_none() && mute.is_none() {
            return Err("say \"to\" or \"by\" in percent, or \"mute\"".into());
        }
        const DEVICE: &str =
            "this output can only be changed on the device itself, or in the app that plays";
        let mut next = Self::default();
        if to.or(by).is_some() {
            let now = self.level.ok_or(DEVICE)?;
            let level = to.unwrap_or(now + by.unwrap_or(0.0)).clamp(0.0, 1.0);
            next.level = Some(level);
            // Who turns it up wants to hear it, and who turns it down does not.
            if level > now || level > 0.0 && to.is_some() {
                next.muted = self.muted.map(|_| false);
            }
        }
        if mute.is_some() {
            let can = self.level.map_or(
                DEVICE,
                |_| "this output cannot be muted or unmuted, so set the volume to 0 or back",
            );
            self.muted.ok_or(can)?;
            next.muted = mute;
        }
        Ok(next)
    }
    /// The sound in words.
    pub fn name(&self) -> String {
        match (self.muted, self.level) {
            (Some(true), _) => "muted".into(),
            (_, Some(level)) => format!("{:.0}%", level * 100.0),
            _ => "on".into(),
        }
    }
}
/// What `action` does, for the user.
pub fn step(action: &Value) -> String {
    match (
        action["to"].as_f64(),
        action["by"].as_f64(),
        action["mute"].as_bool(),
    ) {
        (Some(to), ..) => format!("Set the volume to {to:.0}%"),
        (_, Some(by), _) if by < 0.0 => "Turn the volume down".into(),
        (_, Some(_), _) => "Turn the volume up".into(),
        (.., Some(false)) => "Unmute the sound".into(),
        _ => "Mute the sound".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_volume_moves_to_a_place_or_by_a_step() {
        let now = Sound {
            level: Some(0.5),
            muted: Some(false),
        };
        let level = |action: Value| now.after(&action).unwrap().level.unwrap();
        assert!((level(json!({"to":30})) - 0.3).abs() < 1e-9);
        assert!((level(json!({"by":-15})) - 0.35).abs() < 1e-9);
        assert_eq!(level(json!({"by":80})), 1.0);
        assert_eq!(level(json!({"to":-4})), 0.0);
        for wrong in [json!({}), json!({"to":"loud"}), json!({"mute":"yes"})] {
            assert!(now.after(&wrong).is_err(), "{wrong}");
        }
    }
    #[test]
    fn sound_that_gets_a_volume_is_heard_again() {
        let now = Sound {
            level: Some(0.5),
            muted: Some(true),
        };
        let muted = |action: Value| now.after(&action).unwrap().muted;
        assert_eq!(muted(json!({"by":10})), Some(false));
        assert_eq!(muted(json!({"to":40})), Some(false));
        // What an action does not name stays as it is then, also when it changed meanwhile.
        assert_eq!(muted(json!({"by":-10})), None);
        assert_eq!(muted(json!({"to":0})), None);
        assert_eq!(muted(json!({"mute":false})), Some(false));
        let mute = now.after(&json!({"mute":true})).unwrap();
        assert_eq!(mute.level, None);
    }
    #[test]
    fn an_output_without_a_volume_says_so() {
        let now = Sound::default();
        let problem = |action: Value| now.after(&action).unwrap_err();
        assert!(problem(json!({"to":30})).contains("on the device itself"));
        for mute in [true, false] {
            let problem = problem(json!({"mute":mute}));
            assert!(problem.contains("on the device itself"), "{problem}");
        }
        let now = Sound {
            level: Some(0.5),
            muted: None,
        };
        let problem = now.after(&json!({"mute":true})).unwrap_err();
        assert!(problem.contains("volume to 0"), "{problem}");
    }
}
