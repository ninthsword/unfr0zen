//! Whether the room and backplate temperatures go out as the unit's screen
//! shows them (bridge::on_screen), the default, or as the unit measures
//! them, to the hundredth of a degree: MQTT's stock_temperature_rounding.
//! Without it, the setpoints are also taken and given to the tenth in °C
//! (commands::Step), and the external thermometer's reading goes out as given
//! rather than to the tenth; a Nest Temperature Sensor sends only tenths.
//! The choice is kept through restarts in its store, which holds "off"
//! while rounding is off.
//!
//! The dial's step is here too: on a remote thermostat it is no finer than
//! that of the device it sets.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use crate::cloud::json::{sprint, Fields};
use crate::thermostat::commands::Step;

type Watcher = Box<dyn Fn() + Send + Sync>;

pub struct Rounding {
    rounded: AtomicBool,
    /// The steps in a degree of what a remote follows: the thermostat, then
    /// another device that cools; 0 for none.
    followed: [AtomicU32; 2],
    store: Mutex<Option<PathBuf>>,
    watchers: Mutex<Vec<Watcher>>,
}

impl Default for Rounding {
    fn default() -> Self {
        Rounding {
            rounded: AtomicBool::new(true),
            followed: Default::default(),
            store: Mutex::default(),
            watchers: Mutex::default(),
        }
    }
}

impl Rounding {
    /// Whether temperatures go out as the screen shows them.
    pub fn rounded(&self) -> bool {
        self.rounded.load(Ordering::Relaxed)
    }

    /// The steps in a degree of what is followed.
    pub fn followed(&self) -> [u32; 2] {
        [0, 1].map(|i| self.followed[i].load(Ordering::Relaxed))
    }

    pub fn follow(&self, parts: [u32; 2]) {
        for (kept, new) in self.followed.iter().zip(parts) {
            kept.store(new, Ordering::Relaxed);
        }
    }

    /// The dial's step, by the unit's device and shared buckets.
    pub(crate) fn step(&self, dev: &Fields, shared: &Fields) -> Step {
        step(self.rounded(), self.followed(), dev, shared)
    }

    /// Takes the choice kept at `path`, and keeps the next ones there.
    pub fn keep(&self, path: &Path) {
        let kept = std::fs::read_to_string(path).ok();
        self.rounded.store(kept.as_deref().map(str::trim) != Some("off"), Ordering::Relaxed);
        *self.store.lock().unwrap() = Some(path.into());
    }

    /// Rounds temperatures, or not, from now on and after a restart.
    pub fn set(&self, rounded: bool) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        if let Some(path) = store.as_deref() {
            let text: &[u8] = if rounded { b"on" } else { b"off" };
            crate::system::durable::replace(path, text, 0o644).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let changed = self.rounded.swap(rounded, Ordering::Relaxed) != rounded;
        drop(store);
        if changed {
            for w in self.watchers.lock().unwrap().iter() {
                w();
            }
        }
        Ok(())
    }

    /// Calls f whenever the choice changes.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        self.watchers.lock().unwrap().push(Box::new(f));
    }
}

/// The dial's step with the stock rounding or without, following devices of
/// so many steps in a degree.
pub(crate) fn step(rounded: bool, followed: [u32; 2], dev: &Fields, shared: &Fields) -> Step {
    if sprint(dev.get("temperature_scale")) == "F" {
        return Step::Fahrenheit;
    }
    let [thermostat, cooling] = followed;
    let cools = sprint(shared.get("target_temperature_type")) == "cool";
    match if cools && cooling != 0 { cooling } else { thermostat } {
        1 => Step::Whole,
        2 => Step::Half,
        _ => Step::of(false, rounded),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    #[test]
    fn rounding_is_on_until_turned_off_and_the_choice_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("nestlocal-rounding-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rounding");
        let _ = std::fs::remove_file(&path);

        let rounding = Rounding::default();
        rounding.keep(&path);
        assert!(rounding.rounded(), "no store: rounded");
        let told = Arc::new(AtomicUsize::new(0));
        let count = told.clone();
        rounding.on_change(move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        rounding.set(false).unwrap();
        rounding.set(false).unwrap();
        assert!(!rounding.rounded());
        assert_eq!(told.load(Ordering::Relaxed), 1, "told of a change alone");

        let restarted = Rounding::default();
        restarted.keep(&path);
        assert!(!restarted.rounded());
        restarted.set(true).unwrap();
        let again = Rounding::default();
        again.keep(&path);
        assert!(again.rounded());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
