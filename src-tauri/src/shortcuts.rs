use crate::lock::Locked;
use std::sync::Mutex;
use tauri_plugin_global_shortcut::{Code, Shortcut};

pub trait Registry {
    fn registered(&self, key: Shortcut) -> bool;
    fn register(&mut self, key: Shortcut) -> Result<(), String>;
    fn unregister(&mut self, key: Shortcut) -> Result<(), String>;
}
impl<R: Registry> Registry for &mut R {
    fn registered(&self, key: Shortcut) -> bool {
        (**self).registered(key)
    }
    fn register(&mut self, key: Shortcut) -> Result<(), String> {
        (**self).register(key)
    }
    fn unregister(&mut self, key: Shortcut) -> Result<(), String> {
        (**self).unregister(key)
    }
}

/// What a registered shortcut does.
#[derive(Debug, PartialEq)]
pub enum Use {
    Dictate,
    /// Opens or hides the computer use widget.
    Widget,
    /// Stops the computer use request that runs.
    Stop,
    Nothing,
}
/// `capturing` tells whether the user is choosing a shortcut. Only Stop works then.
pub fn purpose(key: &Shortcut, settings: &crate::storage::Settings, capturing: bool) -> Use {
    let is = |value: &str| {
        value
            .parse::<Shortcut>()
            .is_ok_and(|set| set.id() == key.id())
    };
    if is(&settings.hotkey) {
        if capturing {
            Use::Nothing
        } else {
            Use::Dictate
        }
    } else if settings.computer_use.key().is_some_and(is) {
        if capturing { Use::Nothing } else { Use::Widget }
    } else if key.id() == escape().id() {
        Use::Stop
    } else {
        Use::Nothing
    }
}
fn escape() -> Shortcut {
    Shortcut::new(None, Code::Escape)
}
/// Escape, taken from every app while a request runs or is spoken, so it ends that from
/// anywhere. Dropping the last one gives Escape back.
pub struct Escape<'a, R: Registry> {
    holders: &'a Mutex<usize>,
    registry: R,
}
impl<'a, R: Registry> Escape<'a, R> {
    /// Nothing when there are no shortcuts or another app has Escape. The main thread does the
    /// registration while `holders` is locked, so it may never lock `holders`.
    pub fn take(holders: &'a Mutex<usize>, registry: Option<R>) -> Option<Self> {
        let mut registry = registry?;
        let mut count = holders.locked();
        if *count == 0 {
            registry.register(escape()).ok()?;
        }
        *count += 1;
        drop(count);
        Some(Self { holders, registry })
    }
}
impl<R: Registry> Drop for Escape<'_, R> {
    fn drop(&mut self) {
        let mut count = self.holders.locked();
        *count -= 1;
        if *count == 0 {
            let _ = self.registry.unregister(escape());
        }
    }
}

pub fn replace(
    registry: &mut impl Registry,
    old: &str,
    new: &str,
    save: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let new: Shortcut = new.parse().map_err(|_| "Invalid shortcut")?;
    let old = old.parse::<Shortcut>().ok();
    let already_registered = registry.registered(new);
    let remove_old = old.filter(|key| key.id() != new.id() && registry.registered(*key));
    if !already_registered {
        registry.register(new)?;
    }
    if let Some(old) = remove_old
        && let Err(error) = registry.unregister(old)
    {
        if !already_registered {
            let _ = registry.unregister(new);
        }
        return Err(error);
    }
    if let Err(error) = save() {
        let restore = remove_old.map(|old| registry.register(old)).transpose();
        let cleanup = if !already_registered {
            registry.unregister(new)
        } else {
            Ok(())
        };
        if restore.is_err() || cleanup.is_err() {
            return Err(format!(
                "{error}. Shortcut rollback failed; choose a new shortcut"
            ));
        }
        return Err(error);
    }
    Ok(())
}
pub fn pause(registry: &mut impl Registry, value: &str) -> Result<Option<Shortcut>, String> {
    let key = value
        .parse::<Shortcut>()
        .ok()
        .filter(|key| registry.registered(*key));
    if let Some(key) = key {
        registry.unregister(key)?;
    }
    Ok(key)
}
/// Unregisters the shortcuts of dictation and computer use, and returns those to resume.
pub fn pause_all(
    registry: &mut impl Registry,
    settings: &crate::storage::Settings,
) -> Result<Vec<Shortcut>, String> {
    let mut paused: Vec<Shortcut> = vec![];
    for value in [Some(&*settings.hotkey), settings.computer_use.key()] {
        match pause(registry, value.unwrap_or_default()) {
            Ok(key) => paused.extend(key),
            Err(error) => {
                let _ = resume_all(registry, paused);
                return Err(error);
            }
        }
    }
    Ok(paused)
}
pub fn resume(registry: &mut impl Registry, key: Shortcut) -> Result<(), String> {
    if !registry.registered(key) {
        registry.register(key)?;
    }
    Ok(())
}
/// Registers each shortcut again, also after one failed. Returns the first failure.
pub fn resume_all(registry: &mut impl Registry, paused: Vec<Shortcut>) -> Result<(), String> {
    let mut result = Ok(());
    for key in paused {
        result = result.and(resume(registry, key));
    }
    result
}
/// Refuses one shortcut for both dictation and computer use. `replace` cannot see this,
/// because a registered shortcut looks like its own.
pub fn check_distinct(settings: &crate::storage::Settings) -> Result<(), String> {
    let id = |value: &str| value.parse::<Shortcut>().ok().map(|key| key.id());
    let other = settings.computer_use.key().and_then(id);
    if other.is_some() && other == id(&settings.hotkey) {
        return Err("Dictation and computer use need different shortcuts".into());
    }
    Ok(())
}
pub struct NativeRegistry<'a>(pub &'a tauri::AppHandle);
impl<'a> NativeRegistry<'a> {
    /// Nothing where the desktop has no global shortcuts. Using them there would panic.
    pub fn find(app: &'a tauri::AppHandle) -> Option<Self> {
        use tauri::Manager;
        app.try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>()
            .map(|_| Self(app))
    }
}
impl Registry for NativeRegistry<'_> {
    fn registered(&self, key: Shortcut) -> bool {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        self.0.global_shortcut().is_registered(key)
    }
    fn register(&mut self, key: Shortcut) -> Result<(), String> {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        self.0.global_shortcut().register(key).map_err(|_| {
            "Shortcut is in use or cannot be registered. Choose another shortcut".into()
        })
    }
    fn unregister(&mut self, key: Shortcut) -> Result<(), String> {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        self.0
            .global_shortcut()
            .unregister(key)
            .map_err(|_| "Cannot unregister the previous shortcut".into())
    }
}
#[cfg(test)]
pub mod tests {
    use super::*;
    use std::collections::HashSet;
    #[derive(Default)]
    pub struct Fake {
        pub keys: HashSet<u32>,
        fail_register: bool,
    }
    impl Registry for Fake {
        fn registered(&self, key: Shortcut) -> bool {
            self.keys.contains(&key.id())
        }
        fn register(&mut self, key: Shortcut) -> Result<(), String> {
            if self.fail_register || !self.keys.insert(key.id()) {
                return Err("Already registered".into());
            }
            Ok(())
        }
        fn unregister(&mut self, key: Shortcut) -> Result<(), String> {
            self.keys.remove(&key.id());
            Ok(())
        }
    }
    fn key(value: &str) -> Shortcut {
        value.parse().unwrap()
    }
    #[test]
    fn escape_is_taken_while_a_request_runs_and_given_back() {
        let holders = Mutex::new(0);
        let mut registry = Fake::default();
        let taken = Escape::take(&holders, Some(&mut registry));
        assert!(taken.as_ref().unwrap().registry.registered(escape()));
        drop(taken);
        assert!(registry.keys.is_empty());
        // Another app has it.
        registry.keys.insert(escape().id());
        assert!(Escape::take(&holders, Some(&mut registry)).is_none());
        assert_eq!(registry.keys.len(), 1);
        assert!(Escape::take(&holders, None::<Fake>).is_none());
        assert_eq!(*holders.locked(), 0);
    }
    #[test]
    fn escape_stays_taken_until_the_last_one_lets_go() {
        #[derive(Clone, Default)]
        struct Shared(std::sync::Arc<Mutex<Fake>>);
        impl Registry for Shared {
            fn registered(&self, key: Shortcut) -> bool {
                self.0.locked().registered(key)
            }
            fn register(&mut self, key: Shortcut) -> Result<(), String> {
                self.0.locked().register(key)
            }
            fn unregister(&mut self, key: Shortcut) -> Result<(), String> {
                self.0.locked().unregister(key)
            }
        }
        let (holders, registry) = (Mutex::new(0), Shared::default());
        let request = Escape::take(&holders, Some(registry.clone())).unwrap();
        let speech = Escape::take(&holders, Some(registry.clone())).unwrap();
        drop(request);
        assert!(registry.registered(escape()));
        drop(speech);
        assert!(!registry.registered(escape()));
    }
    #[test]
    fn only_escape_works_while_a_shortcut_is_chosen() {
        let mut settings = crate::storage::Settings::default();
        settings.computer_use.enabled = true;
        let hotkey = key(&settings.hotkey);
        let widget = key(&settings.computer_use.shortcut);
        let uses = |settings: &_, capturing| {
            [hotkey, widget, escape(), key("F9")].map(|key| purpose(&key, settings, capturing))
        };
        use Use::*;
        assert_eq!(uses(&settings, false), [Dictate, Widget, Stop, Nothing]);
        assert_eq!(uses(&settings, true), [Nothing, Nothing, Stop, Nothing]);
        settings.computer_use.enabled = false;
        assert_eq!(uses(&settings, false)[1], Nothing);
    }
    #[test]
    fn equivalent_spellings_do_not_unregister_the_active_shortcut() {
        let old = "Control+Shift+KeyK";
        let new = "Shift+Control+K";
        let mut registry = Fake::default();
        registry.register(key(old)).unwrap();
        replace(&mut registry, old, new, || Ok(())).unwrap();
        assert!(registry.registered(key(new)));
        assert_eq!(registry.keys.len(), 1);
    }
    #[test]
    fn failed_persistence_restores_only_the_previous_shortcut() {
        let mut registry = Fake::default();
        let old = "Control+KeyK";
        let new = "Control+KeyJ";
        registry.register(key(old)).unwrap();
        assert!(replace(&mut registry, old, new, || Err("Cannot save".into())).is_err());
        assert!(registry.registered(key(old)));
        assert!(!registry.registered(key(new)));
    }
    #[test]
    fn unavailable_old_shortcut_is_not_restored_when_capture_ends() {
        let mut registry = Fake::default();
        let paused = pause(&mut registry, "Control+KeyK").unwrap();
        assert!(paused.is_none());
        assert!(!registry.registered(key("Control+KeyK")));
        assert!(registry.keys.is_empty());
    }
    #[test]
    fn replacement_registers_only_new_shortcut_and_saves_once() {
        let mut registry = Fake::default();
        let old = "Control+KeyK";
        let new = "Control+KeyJ";
        registry.register(key(old)).unwrap();
        let saved = std::cell::Cell::new(false);
        replace(&mut registry, old, new, || {
            saved.set(true);
            Ok(())
        })
        .unwrap();
        assert!(saved.get());
        assert!(!registry.registered(key(old)));
        assert!(registry.registered(key(new)));
    }
    #[test]
    fn both_shortcuts_pause_while_a_new_one_is_pressed() {
        let mut settings = crate::storage::Settings::default();
        let mut registry = Fake::default();
        let (dictation, computer) = (key(&settings.hotkey), key(&settings.computer_use.shortcut));
        registry.register(dictation).unwrap();
        assert_eq!(pause_all(&mut registry, &settings), Ok(vec![dictation]));
        registry.register(dictation).unwrap();
        registry.register(computer).unwrap();
        settings.computer_use.enabled = true;
        let paused = pause_all(&mut registry, &settings).unwrap();
        assert_eq!(paused, [dictation, computer]);
        assert!(registry.keys.is_empty());
    }
    #[test]
    fn a_shortcut_that_another_app_took_does_not_keep_the_other_one_away() {
        struct Taken(Fake, Shortcut);
        impl Registry for Taken {
            fn registered(&self, key: Shortcut) -> bool {
                self.0.registered(key)
            }
            fn register(&mut self, key: Shortcut) -> Result<(), String> {
                if key == self.1 {
                    return Err("In use".into());
                }
                self.0.register(key)
            }
            fn unregister(&mut self, key: Shortcut) -> Result<(), String> {
                self.0.unregister(key)
            }
        }
        let (dictation, computer) = (key("Control+KeyK"), key("Control+KeyJ"));
        for (taken, other) in [(dictation, computer), (computer, dictation)] {
            let mut registry = Taken(Fake::default(), taken);
            let resumed = resume_all(&mut registry, vec![dictation, computer]);
            assert_eq!(resumed, Err("In use".into()));
            assert!(registry.registered(other));
        }
    }
    #[test]
    fn dictation_and_computer_use_cannot_share_a_shortcut() {
        let mut settings = crate::storage::Settings {
            hotkey: "Shift+CommandOrControl+K".into(),
            ..Default::default()
        };
        assert_eq!(check_distinct(&settings), Ok(()));
        settings.computer_use.enabled = true;
        assert!(check_distinct(&settings).is_err());
        settings.hotkey = "Shift+CommandOrControl+J".into();
        assert_eq!(check_distinct(&settings), Ok(()));
    }
}
