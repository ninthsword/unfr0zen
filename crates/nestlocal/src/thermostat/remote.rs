//! A remote thermostat (-remote): a unit that switches no equipment of its
//! own and stands in for another thermostat, which Home Assistant keeps it in
//! step with. nlclient simulates the wiring (its backplate simulator's
//! settings in client.config), so it offers the other thermostat's modes and
//! sends the base no switch commands. On a base it keeps the base's sensors;
//! without one, a display on USB power, the whole base is simulated, its
//! temperature made up unless an external temperature regulates (sensor/).
//!
//! nlclient reads client.config once, as it starts. `prepare` writes the
//! unit's with those settings to CONFIG before that, and nestlocal.init binds
//! it over the unit's own; `keep` restarts nlclient when a base comes or goes,
//! or the other thermostat's equipment turns out to be other. nlclient opens
//! on "The wiring to your equipment has changed" when the terminals differ
//! from those its settings have, so the simulated ones are written there too,
//! and the unit's own kept beside them for when it is no remote any more.
//!
//! What the other thermostat has and does comes as one value, over any
//! protocol (STATUSES). nlclient's patched screen code
//! (platform/common/nlclient/src/remote.h) shows it, from SWITCHES.
//!
//! What else Home Assistant has it stand in for comes beside that, as JSON
//! over MQTT alone (`Devices`): a fan, a humidifier or dehumidifier on the
//! simulated * terminal, the room's humidity, and the temperature and
//! humidity steps the dial goes by.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::cloud::json::{truthy, Fields};
use crate::cloud::store::Store;
use crate::logf;
use crate::nlclient::{nlsettings, settings_ui};
use crate::sensor::boot_time;
use crate::system::clock::monit_nlclient;
use crate::thermostat::bridge::Bridge;

/// The command, its MQTT topic and its key in the state.
pub const COMMAND: &str = "remote_status";
/// The device bucket's field keeping the other thermostat's equipment.
pub const FIELD: &str = "unfr0zen_remote_equipment";
const STOCK_CONFIG: &str = "/etc/nestlabs/client.config";
const CONFIG: &str = "/var/run/unfr0zen/client.config";
/// The other devices' command, its MQTT topic and its key in the state.
pub const DEVICES: &str = "remote_devices";
/// The device bucket's field keeping what is on the * terminal, "" for nothing.
pub const STAR_FIELD: &str = "unfr0zen_remote_star";
/// The target humidity on a remote, %: what its Humidity screen offers
/// (platform/common/theme/humidity.h).
pub const HUMIDITY: std::ops::RangeInclusive<f64> = 30.0..=70.0;
pub const DEFAULT_HUMIDITY_STEP: u32 = 5;
/// "heat cool fan humidify dehumidify", 0 or 1 each: what nlclient shows running.
const SWITCHES: &str = "remote";
/// The steps in a degree of the thermostat followed and of the cooling beside
/// it, the humidity step in %, and the room's humidity in hundredths of a %, or nothing
/// (platform/common/theme/theme.c).
const PARTS: &str = "remote.parts";
const COOLING_PARTS: &str = "remote.cooling_parts";
const HUMIDITY_STEP: &str = "remote.humidity_step";
const ROOM_HUMIDITY: &str = "remote.humidity";
/// How long a status counts: Home Assistant sends it again every 5 minutes.
const EXPIRY: Duration = Duration::from_secs(15 * 60);
const POLL: Duration = Duration::from_secs(5);
/// How many polls in a row must want another config before nlclient restarts:
/// a display being seated on its base reads as on and off it.
const SETTLED: u32 = 3;
/// The least time between two restarts: monit takes 5 within 100 cycles of
/// 5 s for a crashing nlclient, and runs the firmware's recovery.
const RESTART_GAP: Duration = Duration::from_secs(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Equipment {
    Heat,
    Cool,
    HeatCool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Idle,
    Fan,
    Heating,
    Cooling,
}

/// What the * terminal has: nlclient's star_type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Star {
    Humidifier,
    Dehumidifier,
}

impl Star {
    fn name(self) -> &'static str {
        match self {
            Star::Humidifier => "humidifier",
            Star::Dehumidifier => "dehumidifier",
        }
    }

    pub fn stored(dev: &Fields) -> Option<Star> {
        match dev.get(STAR_FIELD).and_then(|v| v.as_str()) {
            Some("humidifier") => Some(Star::Humidifier),
            Some("dehumidifier") => Some(Star::Dehumidifier),
            _ => None,
        }
    }

    /// nlclient's settings of it.
    fn settings(self) -> [&'static str; 2] {
        match self {
            Star::Humidifier => ["HUMIDIFIER", ""],
            Star::Dehumidifier => ["DEHUMIDIFIER", "STAND-ALONE"],
        }
    }
}

/// The devices beside the thermostat, each absent when none is followed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Devices {
    /// Whether the fan runs, where one other than the equipment's own is followed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fan: Option<bool>,
    /// What the target humidity is kept by, and whether it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub humidity_control: Option<Star>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub humidity_running: bool,
    /// The room's, %.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub humidity: Option<f64>,
    /// The target humidity step, %.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub humidity_step: Option<f64>,
    /// The step of the thermostat itself, °C.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    /// The cooling's, where another device cools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooling_step: Option<f64>,
}

impl Devices {
    pub fn parse(arg: &str) -> Result<Devices, String> {
        // Of a list too, serde would take the fields in turn.
        if !arg.trim_start().starts_with('{') {
            return Err("expected a JSON object".into());
        }
        let devices: Devices = serde_json::from_str(arg).map_err(|e| e.to_string())?;
        if devices.humidity.is_some_and(|h| !(0.0..=100.0).contains(&h)) {
            return Err("expected a humidity of 0-100 %".into());
        }
        if devices.humidity_step.is_some_and(|step| !(step > 0.0 && step <= 20.0)) {
            return Err("expected a humidity step over 0 and up to 20 %".into());
        }
        if [devices.step, devices.cooling_step].into_iter().flatten().any(|step| !(step > 0.0 && step <= 5.0)) {
            return Err("expected a step over 0 and up to 5 °C".into());
        }
        Ok(devices)
    }

    pub fn humidity_step(&self) -> Option<u32> {
        self.humidity_step.map(humidity_step_of)
    }

    /// The steps in a degree of the thermostat and of the cooling, 0 for none.
    pub fn parts(&self) -> [u32; 2] {
        [self.step, self.cooling_step].map(|step| step.map_or(0, parts))
    }
}

/// Each supported step divides both ends of the remote's humidity range.
fn humidity_step_of(step: f64) -> u32 {
    match step {
        s if s <= 1.01 => 1,
        s if s <= 2.01 => 2,
        s if s <= 5.01 => 5,
        _ => 10,
    }
}

/// The dial's steps in a degree that a device's `step` takes all of: one of
/// the dial's between two of them goes by the coarser.
fn parts(step: f64) -> u32 {
    match step {
        s if s <= 0.101 => 10,
        s if s <= 0.501 => 2,
        _ => 1,
    }
}

/// Each status by its name (MQTT) and its number, its place here (Zigbee's
/// attribute, Matter's mode): the equipment, then what it does.
pub const STATUSES: [(&str, Option<(Equipment, Action)>); 11] = [
    ("none", None),
    ("heat idle", Some((Equipment::Heat, Action::Idle))),
    ("heat fan", Some((Equipment::Heat, Action::Fan))),
    ("heat heating", Some((Equipment::Heat, Action::Heating))),
    ("cool idle", Some((Equipment::Cool, Action::Idle))),
    ("cool fan", Some((Equipment::Cool, Action::Fan))),
    ("cool cooling", Some((Equipment::Cool, Action::Cooling))),
    ("heat_cool idle", Some((Equipment::HeatCool, Action::Idle))),
    ("heat_cool fan", Some((Equipment::HeatCool, Action::Fan))),
    ("heat_cool heating", Some((Equipment::HeatCool, Action::Heating))),
    ("heat_cool cooling", Some((Equipment::HeatCool, Action::Cooling))),
];

/// The status a command names.
pub fn parse(arg: &str) -> Result<usize, String> {
    STATUSES.iter().position(|(name, _)| *name == arg).ok_or_else(|| {
        format!("expected one of {}", STATUSES.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", "))
    })
}

impl Equipment {
    /// Its name in the bucket, as the statuses have it.
    fn name(self) -> &'static str {
        match self {
            Equipment::Heat => "heat",
            Equipment::Cool => "cool",
            Equipment::HeatCool => "heat_cool",
        }
    }

    /// The equipment last named; heating and cooling until one is.
    fn stored(dev: &Fields) -> Equipment {
        match dev.get(FIELD).and_then(|v| v.as_str()) {
            Some("heat") => Equipment::Heat,
            Some("cool") => Equipment::Cool,
            _ => Equipment::HeatCool,
        }
    }

    /// The terminals by nlclient's names, wires then pins, with the * one:
    /// client.config's own way, as no hvac type has it.
    fn terminals(self) -> [&'static str; 2] {
        match self {
            Equipment::Heat => ["W1,G,Rh,STAR", "W1,Rh,G,STAR"],
            Equipment::Cool => ["Y1,G,Rc,STAR", "Y1,Rc,G,STAR"],
            Equipment::HeatCool => ["W1,Y1,G,C,Rh,STAR", "W1,Y1,C,Rh,G,STAR"],
        }
    }

    /// client.config's backplatesimulationhvactype: 1H, 1C or 1H1C.
    fn hvac_type(self) -> &'static str {
        match self {
            Equipment::Heat => "15",
            Equipment::Cool => "16",
            Equipment::HeatCool => "1",
        }
    }

    /// The terminals nlclient finds with that wiring simulated, as it keeps
    /// them in its settings.
    fn wiring(self, star: Option<Star>) -> [(&'static str, String); 2] {
        let (wires, pins) = match self {
            Equipment::Heat => ("1,0,1,0,0,0,0,0,0,0,1,0,0", "100011000000000"),
            Equipment::Cool => ("0,1,1,0,0,0,0,0,0,1,0,0,0", "010101000000000"),
            Equipment::HeatCool => ("1,1,1,0,0,0,0,0,1,0,1,0,0", "111011000000000"),
        };
        let (mut wires, mut pins) = (wires.to_owned(), pins.to_owned());
        if star.is_some() {
            wires.replace_range(2 * STAR..2 * STAR + 1, "1");
            pins.replace_range(STAR..STAR + 1, "1");
        }
        [(WIRING[0], wires), (WIRING[1], pins)]
    }
}

/// client.config's key, of this file's own, for what is on the * terminal,
/// which nlclient has in its settings alone.
const KIND: &str = "unfr0zenstar";
/// The * terminal's place among the wires and among the pins.
const STAR: usize = 11;

/// `text`, a client.config, simulating `equipment` and what is on the *
/// terminal, on a base or without one.
fn configure(text: &str, equipment: Equipment, star: Option<Star>, base: bool) -> Result<String, String> {
    let made_up = if base { "0" } else { "1" };
    let mut out = text.to_string();
    // Terminals by name, which the stock file may not have; only read where
    // the type is none.
    let names = if star.is_some() { equipment.terminals() } else { ["", ""] };
    // The last is nothing of nlclient's: a kind alone is another config too.
    let kind = star.map_or("", Star::name);
    let named = [("backplatesimulationhvacwires", names[0]), ("backplatesimulationhvacpins", names[1]), (KIND, kind)];
    for (key, value) in named {
        let start = format!("<a key=\"{key}\" value=\"");
        if let Some(at) = out.find(&start).map(|at| at + start.len()) {
            let end = at + out[at..].find('"').ok_or_else(|| format!("unfinished {key} setting"))?;
            out.replace_range(at..end, value);
        } else if star.is_some() {
            let at =
                out.find("<a key=\"backplatesimulationhvactype\"").ok_or("no backplatesimulationhvactype setting")?;
            out.insert_str(at, &format!("{start}{value}\"/>\n"));
        }
    }
    for (key, value) in [
        ("backplatesimulationrun", made_up),
        ("backplatesimulatetempandhum", made_up),
        ("backplatesimulationhvactype", if star.is_some() { "-1" } else { equipment.hvac_type() }),
    ] {
        let start = format!("<a key=\"{key}\" value=\"");
        let at = out.find(&start).ok_or_else(|| format!("no {key} setting"))? + start.len();
        let end = at + out[at..].find('"').ok_or_else(|| format!("unfinished {key} setting"))?;
        out.replace_range(at..end, value);
    }
    Ok(out)
}

/// Whether the display is on a base: its detect line, active low, read as
/// power::watch does. One that cannot be read counts as on a base, whose
/// sensors nlclient then waits for.
fn on_base() -> bool {
    std::fs::read_to_string(crate::device::current().power.backplate).map_or(true, |text| text.trim() != "0")
}

/// The equipment and the * terminal's to simulate, and client.config as it should be now.
/// nlclient's own path has the unit's config, or with it bound the last one
/// written, whose other settings are the unit's too.
fn wanted(store: &Store, serial: &str) -> Result<(Equipment, Option<Star>, String), String> {
    let dev = store.get(&format!("device.{serial}")).map(|o| o.value).unwrap_or_default();
    let equipment = Equipment::stored(&dev);
    let text = std::fs::read_to_string(STOCK_CONFIG).map_err(|e| format!("{STOCK_CONFIG}: {e}"))?;
    let star = Star::stored(&dev);
    Ok((equipment, star, configure(&text, equipment, star, on_base())?))
}

/// Where the terminals nlclient's settings had before a remote's are kept, a
/// line for each of WIRING, empty for none.
fn kept(settings: &Path) -> PathBuf {
    settings.with_file_name("nestlocal-remote-wiring")
}

/// Those settings, then those of the * terminal's, which a file kept by an
/// earlier version lacks: it never changed them.
const WIRING: [&str; 4] = ["hvac_wires", "hvac_pins", "star_type", "dehumidifier_type"];

/// The base's own hvac_wires on a remote, whose settings have simulated ones.
pub fn own_wires(settings: &Path) -> Option<String> {
    std::fs::read_to_string(kept(settings)).ok()?.lines().next().map(str::to_owned)
}

/// Gives nlclient's settings their own terminals back, on a unit that is no
/// remote any more. Only with nlclient stopped, as it would save over them.
pub fn withdraw(settings: &Path) -> std::io::Result<()> {
    let Ok(own) = std::fs::read_to_string(kept(settings)) else { return Ok(()) };
    let mut b = std::fs::read(settings)?;
    for (key, value) in WIRING.into_iter().zip(own.lines()) {
        b = if value.is_empty() { nlsettings::remove(&b, key) } else { nlsettings::set(&b, key, value)? };
    }
    nlsettings::write(settings, &b)?;
    std::fs::remove_file(kept(settings))
}

/// nlclient's config, in place, as nestlocal.init binds this very file, and
/// the terminals in its settings. Only while nlclient does not run: it writes
/// its settings back as it stops.
fn write(equipment: Equipment, star: Option<Star>, text: &str, settings: &Path) -> Result<(), String> {
    std::fs::create_dir_all(settings_ui::DIR)
        .and_then(|()| std::fs::write(CONFIG, text))
        .map_err(|e| format!("{CONFIG}: {e}"))?;
    wire(equipment, star, settings).map_err(|e| format!("{}: {e}", settings.display()))
}

fn wire(equipment: Equipment, star: Option<Star>, settings: &Path) -> std::io::Result<()> {
    let before = std::fs::read(settings)?;
    // Its own, before the first change to each.
    let mut own = match std::fs::read_to_string(kept(settings)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        own => own.unwrap_or_default(),
    };
    let known = own.lines().count();
    if known < WIRING.len() {
        for key in &WIRING[known..] {
            own += &(String::from_utf8_lossy(nlsettings::value(&before, key).unwrap_or_default()) + "\n");
        }
        crate::system::durable::replace(&kept(settings), own.as_bytes(), 0o600)?;
    }
    let mut b = before.clone();
    for (key, value) in equipment.wiring(star) {
        b = nlsettings::set(&b, key, &value)?;
    }
    let mut own = own.lines().skip(2);
    let stars: [&str; 2] = match star {
        Some(star) => star.settings(),
        None => std::array::from_fn(|_| own.next().unwrap_or_default()),
    };
    for (key, value) in WIRING[2..].iter().zip(stars) {
        b = if value.is_empty() { nlsettings::remove(&b, key) } else { nlsettings::set(&b, key, value)? };
    }
    if b != before {
        nlsettings::write(settings, &b)?;
    }
    Ok(())
}

/// Whether nlclient is known not to run.
pub fn stopped() -> bool {
    let running = std::process::Command::new("pidof").arg("nlclient").output();
    running.is_ok_and(|pid| pid.status.code() == Some(1))
}

/// Stops nlclient, writes its files and starts it again.
async fn rewire(equipment: Equipment, star: Option<Star>, text: &str, settings: &Path) -> Result<(), String> {
    if !monit_nlclient("stop").await {
        return Err("monit did not stop nlclient".into());
    }
    let mut written = Err("nlclient did not stop".into());
    for _ in 0..120 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if stopped() {
            written = write(equipment, star, text, settings);
            break;
        }
    }
    if !monit_nlclient("start").await {
        return Err("monit did not start nlclient".into());
    }
    written
}

/// What nlclient's switches show: the fan's own, where one is followed, else
/// the equipment's, whose cooling runs it too, as a conventional system does.
fn switches(action: Action, devices: &Devices) -> String {
    let on = |state: Action| u8::from(action == state);
    let fan = u8::from(devices.fan.unwrap_or(matches!(action, Action::Fan | Action::Cooling)));
    let runs = |star: Star| u8::from(devices.humidity_running && devices.humidity_control == Some(star));
    let (humidify, dehumidify) = (runs(Star::Humidifier), runs(Star::Dehumidifier));
    format!("{} {} {fan} {humidify} {dehumidify}\n", on(Action::Heating), on(Action::Cooling))
}

fn show(action: Action, devices: &Devices) {
    if cfg!(test) {
        return;
    }
    let line = switches(action, devices);
    if let Err(e) = settings_ui::publish(SWITCHES, line.as_bytes()) {
        logf!("remote thermostat: {e}");
    }
}

/// Before nlclient starts: its config, and its switches off until the first
/// status. With nlclient running (nestlocal restarted alone) `keep` changes
/// its config, as nlclient would not read it.
pub fn prepare(store: &Store, serial: &str, settings: &Path) {
    clear_rooms();
    if stopped() {
        if let Err(e) =
            wanted(store, serial).and_then(|(equipment, star, text)| write(equipment, star, &text, settings))
        {
            logf!("remote thermostat: {e}");
        }
    }
    show(Action::Idle, &Devices::default());
    // What an earlier nestlocal was told: Home Assistant tells this one again.
    show_devices(&Devices::default());
}

/// The devices' files for the screen: gone with what they tell.
fn device_files(devices: &Devices) -> [(&'static str, Option<String>); 4] {
    let humidity = devices.humidity.map(|h| format!("{:.0}\n", h * 100.0));
    let [followed, cooling] = devices.parts().map(|n| (n != 0).then(|| format!("{n}\n")));
    let step = devices.humidity_step().map(|n| format!("{n}\n"));
    [(ROOM_HUMIDITY, humidity), (PARTS, followed), (COOLING_PARTS, cooling), (HUMIDITY_STEP, step)]
}

fn show_devices(devices: &Devices) {
    if cfg!(test) {
        return;
    }
    for (name, text) in device_files(devices) {
        let done = match text {
            Some(text) => settings_ui::publish(name, text.as_bytes()),
            None => match std::fs::remove_file(Path::new(settings_ui::DIR).join(name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        };
        if let Err(e) = done {
            logf!("remote thermostat: {name}: {e}");
        }
    }
}

pub const ROOMS: &str = "remote_rooms";
pub const ROOM_PICK: &str = "remote_room_pick";
// custom_screen.c's ROOM_ID_SIZE includes one more byte for the terminator.
const ROOM_ID_MAX: usize = 128;
const ROOM_LABEL_MAX: usize = 64;
const ROOM_SUBTITLE_MAX: usize = 32;
const MAX_ROOMS: usize = 16;
const ROOMS_CATALOG: &str = "rooms.catalog";
const ROOMS_STATUS: &str = "rooms.status";
const ROOMS_SUBTITLE: &str = "rooms.subtitle";
const ROOM_REQUEST: &str = "room.request";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomEntry {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RemoteRooms {
    pub active: String,
    pub subtitle: String,
    pub rooms: Vec<RoomEntry>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RoomPick {
    pub id: String,
    pub seq: u64,
}

#[derive(Default)]
struct RoomsState {
    rooms: RemoteRooms,
    pick: Option<RoomPick>,
    last_seq: u64,
}

impl RemoteRooms {
    pub fn parse(arg: &str) -> Result<Self, String> {
        if !arg.trim_start().starts_with('{') {
            return Err("expected a remote_rooms object".into());
        }
        let rooms: Self = serde_json::from_str(arg).map_err(|e| e.to_string())?;
        let valid = |text: &str, max| text.len() <= max && !text.chars().any(char::is_control);
        if rooms.rooms.len() > MAX_ROOMS || !valid(&rooms.subtitle, ROOM_SUBTITLE_MAX) {
            return Err("invalid room count or subtitle".into());
        }
        for (i, room) in rooms.rooms.iter().enumerate() {
            if room.id.is_empty()
                || room.id.len() > ROOM_ID_MAX
                || room.id.trim() != room.id
                || !room.id.bytes().all(|b| (b' '..=b'~').contains(&b))
                || rooms.rooms[..i].iter().any(|r| r.id == room.id)
            {
                return Err("invalid or duplicate room id".into());
            }
            if room.label.is_empty() || !valid(&room.label, ROOM_LABEL_MAX) || !valid(&room.subtitle, ROOM_SUBTITLE_MAX)
            {
                return Err("invalid room label or subtitle".into());
            }
        }
        if !rooms.active.is_empty() && !rooms.rooms.iter().any(|r| r.id == rooms.active) {
            return Err("unknown active room".into());
        }
        Ok(rooms)
    }

    fn publish_status(&self, dir: &Path) {
        publish_room(dir, ROOMS_STATUS, &self.active);
        publish_room(dir, ROOMS_SUBTITLE, &self.subtitle);
    }
}

fn publish_room(dir: &Path, name: &str, text: &str) {
    if let Err(e) = settings_ui::publish_in(dir, name, text.as_bytes()) {
        logf!("remote: {name}: {e}");
    }
}

pub fn clear_rooms() {
    for name in [ROOMS_CATALOG, ROOMS_STATUS, ROOMS_SUBTITLE, ROOM_REQUEST, "room.request.tmp"] {
        let _ = std::fs::remove_file(Path::new(settings_ui::DIR).join(name));
    }
}

type Watcher = Box<dyn Fn() + Send + Sync>;

/// The other thermostat's status as last sent, and who is told when it changes.
#[derive(Default)]
pub struct Remote {
    /// Its number, and when it came since boot, counting sleep.
    status: Mutex<Option<(usize, Duration)>>,
    /// The devices beside it, and when they came.
    devices: Mutex<Option<(Devices, Duration)>>,
    rooms_state: Mutex<RoomsState>,
    watchers: Mutex<Vec<Watcher>>,
}

impl Remote {
    /// Snapshot both fields together so a pick cannot race MQTT serialization.
    pub fn room_snapshot(&self) -> (RemoteRooms, Option<RoomPick>) {
        let state = self.rooms_state.lock().unwrap();
        (state.rooms.clone(), state.pick.clone())
    }

    pub fn set_rooms(&self, rooms: RemoteRooms) -> bool {
        self.set_rooms_in(Path::new(settings_ui::DIR), rooms)
    }

    fn set_rooms_in(&self, dir: &Path, mut rooms: RemoteRooms) -> bool {
        use std::fmt::Write;
        let mut catalog = String::new();
        for room in &rooms.rooms {
            writeln!(catalog, "{}\t{}", room.id, room.label).unwrap();
            if rooms.subtitle.is_empty() && room.id == rooms.active {
                rooms.subtitle.clone_from(&room.subtitle);
            }
        }
        let mut state = self.rooms_state.lock().unwrap();
        let cleared = state.pick.as_ref().is_some_and(|p| rooms.rooms.is_empty() || p.id == rooms.active);
        if cleared {
            state.pick = None;
        }
        let changed = cleared || state.rooms != rooms;
        state.rooms = rooms;
        publish_room(dir, ROOMS_CATALOG, &catalog);
        state.rooms.publish_status(dir);
        drop(state);
        if changed {
            self.changed();
        }
        changed
    }

    pub fn watch_room_requests(self: Arc<Self>) {
        settings_ui::follow(ROOM_REQUEST, Duration::MAX, move |text| {
            if text.is_some() {
                self.take_room_request_in(Path::new(settings_ui::DIR));
            }
        });
    }

    fn take_room_request_in(&self, dir: &Path) -> bool {
        let Some(text) = settings_ui::claim_in(dir, ROOM_REQUEST) else { return false };
        let id = text.trim_end_matches(['\r', '\n']);
        let mut state = self.rooms_state.lock().unwrap();
        let Some(room) = state.rooms.rooms.iter().find(|r| r.id == id) else { return false };
        let subtitle = room.subtitle.clone();
        let now_ms = chrono::Utc::now().timestamp_millis().max(1) as u64;
        let seq = state.last_seq.saturating_add(1).max(now_ms);
        state.last_seq = seq;
        state.rooms.active = id.into();
        state.rooms.subtitle = subtitle;
        state.pick = Some(RoomPick { id: id.into(), seq });
        state.rooms.publish_status(dir);
        drop(state);
        logf!("remote: room picked {id} (seq {seq})");
        self.changed();
        true
    }

    /// Calls f whenever the status changes.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        self.watchers.lock().unwrap().push(Box::new(f));
    }

    fn changed(&self) {
        for w in self.watchers.lock().unwrap().iter() {
            w();
        }
    }

    /// The status in force, by its number; 0 for none.
    pub fn status(&self) -> usize {
        self.status
            .lock()
            .unwrap()
            .filter(|(_, at)| boot_time().saturating_sub(*at) < EXPIRY)
            .map_or(0, |(status, _)| status)
    }

    /// Takes a status: nlclient shows it, and the equipment it names, if it
    /// is other than `dev` has, is the change to the device bucket.
    pub fn set(&self, status: usize, dev: &Fields) -> Option<Fields> {
        let before = self.status();
        let (equipment, action) = STATUSES[status].1.unzip();
        {
            // Shown under the lock, as `expire` does: the file is the last one's.
            let mut now = self.status.lock().unwrap();
            *now = Some((status, boot_time()));
            show(action.unwrap_or(Action::Idle), &self.devices().unwrap_or_default());
        }
        if status != before {
            self.changed();
        }
        let equipment = equipment.filter(|e| dev.get(FIELD).and_then(|v| v.as_str()) != Some(e.name()))?;
        Some(crate::fields! {FIELD => equipment.name()})
    }

    /// The devices in force; none before any came, or once they stopped coming.
    pub fn devices(&self) -> Option<Devices> {
        let now = self.devices.lock().unwrap();
        now.filter(|(_, at)| boot_time().saturating_sub(*at) < EXPIRY).map(|(devices, _)| devices)
    }

    /// Shows the status in force with other devices; under its lock, as `set` does.
    fn show_again(&self, devices: &Devices) {
        let status = self.status.lock().unwrap();
        let known = status.filter(|(_, at)| boot_time().saturating_sub(*at) < EXPIRY);
        let action = known.and_then(|(number, _)| STATUSES[number].1).map_or(Action::Idle, |(_, action)| action);
        show(action, devices);
    }

    /// Takes the devices: nlclient shows them, and what is on the * terminal,
    /// if it is other than `dev` has, is the change to the device bucket.
    pub fn set_devices(&self, devices: Devices, dev: &Fields) -> Option<Fields> {
        let before = self.devices();
        *self.devices.lock().unwrap() = Some((devices, boot_time()));
        show_devices(&devices);
        self.show_again(&devices);
        if before != Some(devices) {
            self.changed();
        }
        let star = devices.humidity_control;
        (Star::stored(dev) != star).then(|| crate::fields! {STAR_FIELD => star.map_or("", Star::name)})
    }

    /// Whether Home Assistant stopped sending the devices, and they are still kept.
    pub fn devices_are_old(&self) -> bool {
        self.devices.lock().unwrap().is_some_and(|(_, at)| boot_time().saturating_sub(at) >= EXPIRY)
    }

    /// Has the devices as old as the unit's start.
    #[cfg(test)]
    pub fn age_devices(&self) {
        if let Some((_, at)) = &mut *self.devices.lock().unwrap() {
            *at = Duration::ZERO;
        }
    }

    /// Forgets the devices Home Assistant stopped sending. Whether it did now.
    pub fn expire_devices(&self) -> bool {
        let old = |(_, at): &mut (Devices, Duration)| boot_time().saturating_sub(*at) >= EXPIRY;
        let expired = self.devices.lock().unwrap().take_if(old).is_some();
        if expired {
            show_devices(&Devices::default());
            self.show_again(&Devices::default());
        }
        expired
    }

    /// Forgets a status Home Assistant stopped sending. Whether it did now.
    fn expire(&self) -> bool {
        let mut now = self.status.lock().unwrap();
        let expired = now.take_if(|(_, at)| boot_time().saturating_sub(*at) >= EXPIRY).is_some();
        if expired {
            show(Action::Idle, &self.devices().unwrap_or_default());
        }
        expired
    }
}

/// Turns Auto-Schedule and Home/Away Assist off where they are on.
fn turn_off_own(bridge: &Bridge) {
    let device = bridge.store.get(&format!("device.{}", bridge.serial)).map(|o| o.value).unwrap_or_default();
    for setting in ["learning_mode", "auto_away_enable"] {
        if truthy(device.get(setting)) {
            let _ = bridge.apply("remote thermostat", setting, "OFF");
        }
    }
}

/// Expires the status, and restarts nlclient when its wiring should be other
/// than it read; never while an update installs, which keeps it stopped.
/// Keeps off what would have the unit change its own targets.
pub async fn keep(bridge: Arc<Bridge>, remote: Arc<Remote>, settings: PathBuf) {
    let mut differs = 0;
    let mut restarted: Option<Instant> = None;
    // The last rewiring did not finish: nlclient may be stopped, or read another config.
    let mut unfinished = false;
    loop {
        tokio::time::sleep(POLL).await;
        turn_off_own(&bridge);
        if remote.expire() {
            logf!("remote thermostat: no status for {} minutes: shown idle", EXPIRY.as_secs() / 60);
            remote.changed();
        }
        if bridge.expire_devices(&remote) {
            logf!("remote thermostat: no devices for {} minutes: shown idle, its own humidity", EXPIRY.as_secs() / 60);
            remote.changed();
        }
        let Ok((equipment, star, text)) = wanted(&bridge.store, &bridge.serial) else { continue };
        let same = !unfinished && std::fs::read_to_string(CONFIG).is_ok_and(|now| now == text);
        differs = if same { 0 } else { differs + 1 };
        if differs < SETTLED
            || restarted.is_some_and(|at| at.elapsed() < RESTART_GAP)
            || bridge.updates().is_some_and(|u| !u.hold())
        {
            continue;
        }
        differs = 0;
        restarted = Some(Instant::now());
        logf!("remote thermostat: other wiring to simulate: restarting nlclient");
        let rewired = rewire(equipment, star, &text, &settings).await;
        unfinished = rewired.is_err();
        if let Err(e) = rewired {
            logf!("remote thermostat: {e}");
        }
        if let Some(updates) = bridge.updates() {
            updates.let_go();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rooms_reject_ambiguous_or_oversized_catalogs() {
        use serde_json::json;
        for bad in [
            "[]",
            r#"{"other":0}"#,
            r#"{"active":"x"}"#,
            r#"{"rooms":[{"id":"x","label":"X","other":0}]}"#,
            r#"{"rooms":[{"id":"x","label":"X"},{"id":"x","label":"Y"}]}"#,
        ] {
            assert!(RemoteRooms::parse(bad).is_err(), "{bad}");
        }
        let valid = |id: &str, label: &str, subtitle: &str| {
            RemoteRooms::parse(&json!({"rooms":[{"id":id,"label":label,"subtitle":subtitle}]}).to_string()).is_ok()
        };
        for id in ["", " x", "x ", "x\t", "x\n", "x\0", "é", "\u{7f}", &"x".repeat(129)] {
            assert!(!valid(id, "X", ""));
        }
        assert!(!valid("x", "", ""));
        assert!(valid("a b", &"é".repeat(32), &"°".repeat(16)));
        assert!(!valid("x", &"é".repeat(33), ""));
        for bad in ["x\t", "\r", "\n", "\0", "\u{85}", &"°".repeat(17)] {
            assert!(!valid("x", "X", bad));
            assert_eq!(valid("x", bad, ""), bad.len() > ROOM_SUBTITLE_MAX);
            assert!(RemoteRooms::parse(&json!({"subtitle":bad}).to_string()).is_err());
        }
        let mut rooms = Vec::new();
        for i in 0..=MAX_ROOMS {
            rooms.push(json!({"id":i.to_string(),"label":"X"}));
            assert_eq!(RemoteRooms::parse(&json!({"rooms":rooms}).to_string()).is_ok(), i < MAX_ROOMS);
        }
    }

    #[test]
    fn room_picks_are_claimed_once_and_acknowledged_by_active_id() {
        use std::fs;
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let remote = Arc::new(Remote::default());
        let weak = Arc::downgrade(&remote);
        let (tx, rx) = std::sync::mpsc::channel();
        remote.on_change(move || tx.send(weak.upgrade().unwrap().room_snapshot()).unwrap());
        let id = "a".repeat(128);
        let rooms = RemoteRooms::parse(
            &serde_json::json!({"active":id,"rooms":[
                {"id":id,"label":"Séjour 20°","subtitle":"Warm"},{"id":"b","label":"Bedroom"}
            ]})
            .to_string(),
        )
        .unwrap();
        let read = |file| fs::read_to_string(dir.join(file)).unwrap();
        assert!(remote.set_rooms_in(dir, rooms.clone()));
        assert!(!remote.set_rooms_in(dir, rooms.clone()));
        assert_eq!(rx.try_recv().unwrap().0.subtitle, "Warm");
        assert_eq!(read(ROOMS_CATALOG), format!("{id}\tSéjour 20°\nb\tBedroom\n"));
        assert_eq!(read(ROOMS_STATUS), id);
        assert_eq!(read(ROOMS_SUBTITLE), "Warm");
        let path = dir.join(ROOM_REQUEST);
        for invalid in ["unknown", "b ", " b"] {
            fs::write(&path, invalid).unwrap();
            assert!(!remote.take_room_request_in(dir));
            assert!(!path.exists());
        }
        fs::write(&path, "b").unwrap();
        fs::File::open(&path).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(11)).unwrap();
        assert!(!remote.take_room_request_in(dir));
        assert!(!path.exists());
        assert!(rx.try_recv().is_err());
        let mut last = 0;
        for chosen in [id.as_str(), "b", "b"] {
            fs::write(&path, format!("{chosen}\r\n")).unwrap();
            assert!(remote.take_room_request_in(dir));
            assert!(!remote.take_room_request_in(dir));
            let (current, pick) = rx.try_recv().unwrap();
            let pick = pick.unwrap();
            assert_eq!(pick.id, chosen);
            assert_eq!(current.active, chosen);
            assert_eq!(read(ROOMS_STATUS), chosen);
            assert_eq!(read(ROOMS_SUBTITLE), if chosen == "b" { "" } else { "Warm" });
            assert!(pick.seq > last);
            last = pick.seq;
        }
        let mut ack = rooms.clone();
        ack.active = "b".into();
        assert!(remote.set_rooms_in(dir, ack));
        assert!(rx.try_recv().unwrap().1.is_none());
        fs::write(&path, "b").unwrap();
        assert!(remote.take_room_request_in(dir));
        let override_rooms = RemoteRooms { subtitle: "Override".into(), ..rooms };
        assert!(remote.set_rooms_in(dir, override_rooms));
        assert_eq!(read(ROOMS_SUBTITLE), "Override");
        assert!(remote.room_snapshot().1.is_some());
        assert!(remote.set_rooms_in(dir, RemoteRooms::default()));
        assert!(remote.room_snapshot().1.is_none());
        assert_eq!(read(ROOMS_CATALOG), "");
    }

    const STOCK: &str = r#"<a key="backplatesimulationrun" value="0"/>
<a key="backplatesimulatetempandhum" value="0"/>
<a key="backplatesimulationhvactype" value="-1"/>
<a key="cloudregisterurl" value="https://127.0.0.1/entry"/>"#;

    fn values(text: &str) -> Vec<&str> {
        text.lines().map(|l| l.split("value=\"").nth(1).unwrap().split('"').next().unwrap()).collect()
    }

    #[test]
    fn a_base_keeps_its_sensors_and_none_is_simulated_whole() {
        let on = configure(STOCK, Equipment::HeatCool, None, true).unwrap();
        assert_eq!(values(&on), ["0", "0", "1", "https://127.0.0.1/entry"]);
        // From the last config written, as from the unit's own.
        let off = configure(&on, Equipment::Heat, None, false).unwrap();
        assert_eq!(values(&off), ["1", "1", "15", "https://127.0.0.1/entry"]);
        assert_eq!(configure(&off, Equipment::HeatCool, None, true).unwrap(), on);
        assert!(configure("<a key=\"backplatesimulationrun\" value=\"0\"/>", Equipment::Cool, None, true).is_err());
    }

    #[test]
    fn a_humidifier_has_the_terminals_simulated_by_name() {
        let on = configure(STOCK, Equipment::Heat, Some(Star::Humidifier), true).unwrap();
        assert_eq!(
            values(&on),
            ["0", "0", "W1,G,Rh,STAR", "W1,Rh,G,STAR", "humidifier", "-1", "https://127.0.0.1/entry"]
        );
        assert_eq!(configure(&on, Equipment::Heat, Some(Star::Humidifier), true).unwrap(), on, "settled");
        assert_ne!(configure(&on, Equipment::Heat, Some(Star::Dehumidifier), true).unwrap(), on, "another kind");
        let both = configure(&on, Equipment::HeatCool, Some(Star::Dehumidifier), true).unwrap();
        assert_eq!(values(&both)[2..6], ["W1,Y1,G,C,Rh,STAR", "W1,Y1,C,Rh,G,STAR", "dehumidifier", "-1"]);
        let none = configure(&both, Equipment::HeatCool, None, true).unwrap();
        assert_eq!(values(&none)[2..6], ["", "", "", "1"], "no names left to read");
        assert_eq!(configure(&none, Equipment::HeatCool, None, true).unwrap(), none);
    }

    /// nlclient's names of its wires and pins, in the places its settings keep.
    #[test]
    fn the_named_terminals_are_those_of_the_settings() {
        let wires = ["W1", "Y1", "G", "O/B", "AUX/W2", "", "", "Y2", "C", "Rc", "Rh", "STAR", ""];
        let pins = ["W1", "Y1", "C", "Rc", "Rh", "G", "O/B", "AUX/W2", "", "Y2", "", "STAR", "", "", ""];
        for equipment in [Equipment::Heat, Equipment::Cool, Equipment::HeatCool] {
            let [named_wires, named_pins] = equipment.terminals();
            let bits = |all: &[&str], named: &str| -> Vec<&'static str> {
                all.iter().map(|n| if !n.is_empty() && named.split(',').any(|x| x == *n) { "1" } else { "0" }).collect()
            };
            let [(_, set_wires), (_, set_pins)] = equipment.wiring(Some(Star::Humidifier));
            assert_eq!(bits(&wires, named_wires).join(","), set_wires);
            assert_eq!(bits(&pins, named_pins).concat(), set_pins);
        }
    }

    #[test]
    fn humidity_steps_fit_the_remote_range() {
        for (step, want) in
            [(1.0, 1), (1.01, 1), (1.5, 2), (2.0, 2), (2.01, 2), (3.0, 5), (5.0, 5), (5.01, 5), (6.0, 10), (20.0, 10)]
        {
            let devices = Devices::parse(&format!(r#"{{"humidity_step":{step}}}"#)).unwrap();
            assert_eq!(devices.humidity_step(), Some(want), "{step}");
        }
        for step in [0.0, -1.0, 20.1] {
            assert!(Devices::parse(&format!(r#"{{"humidity_step":{step}}}"#)).is_err());
        }
        for (step, text) in [(Some(1.0), Some("1\n")), (Some(3.0), Some("5\n")), (None, None)] {
            let files = device_files(&Devices { humidity_step: step, ..Devices::default() });
            assert!(files.contains(&(HUMIDITY_STEP, text.map(String::from))));
        }
    }

    #[test]
    fn devices_are_shown_beside_the_equipment() {
        let parse = |text: &str| Devices::parse(text).unwrap();
        assert_eq!(switches(Action::Cooling, &Devices::default()), "0 1 1 0 0\n");
        assert_eq!(switches(Action::Cooling, &parse(r#"{"fan":false}"#)), "0 1 0 0 0\n");
        assert_eq!(switches(Action::Heating, &parse(r#"{"fan":true}"#)), "1 0 1 0 0\n");
        let running = |kind: &str| parse(&format!(r#"{{"humidity_control":"{kind}","humidity_running":true}}"#));
        assert_eq!(switches(Action::Idle, &running("humidifier")), "0 0 0 1 0\n");
        assert_eq!(switches(Action::Idle, &running("dehumidifier")), "0 0 0 0 1\n");
        assert_eq!(switches(Action::Idle, &parse(r#"{"humidity_control":"humidifier"}"#)), "0 0 0 0 0\n");
        for (step, want) in [(0.05, 10), (0.1, 10), (0.2, 2), (0.25, 2), (0.5, 2), (1.0, 1), (2.0, 1)] {
            assert_eq!(parts(step), want, "{step}");
        }
        assert_eq!(parse(r#"{"step":1,"cooling_step":0.5}"#).parts(), [1, 2]);
        assert_eq!((parse(r#"{"step":0.1}"#).parts(), parse("{}").parts()), ([10, 0], [0, 0]));
        for bad in [
            "",
            "[]",
            r#"{"humidity":101}"#,
            r#"{"cooling_step":0}"#,
            r#"{"step":6}"#,
            r#"{"fan":"on"}"#,
            r#"{"other":1}"#,
        ] {
            assert!(Devices::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn devices_expire_and_only_another_kind_changes_the_bucket() {
        let remote = Remote::default();
        assert_eq!(remote.devices(), None);
        let humidifier = Devices { humidity_control: Some(Star::Humidifier), ..Devices::default() };
        let change = remote.set_devices(humidifier, &Fields::new()).unwrap();
        assert_eq!(change, crate::fields! {STAR_FIELD => "humidifier"});
        assert_eq!(remote.set_devices(Devices { humidity: Some(40.0), ..humidifier }, &change), None);
        assert_eq!(remote.devices().unwrap().humidity, Some(40.0));
        assert_eq!(remote.set_devices(Devices::default(), &change), Some(crate::fields! {STAR_FIELD => ""}));
        assert_eq!(remote.set_devices(Devices::default(), &Fields::new()), None);
        assert!(!remote.expire_devices());
        *remote.devices.lock().unwrap() = Some((humidifier, Duration::ZERO));
        assert_eq!(remote.expire_devices(), boot_time() >= EXPIRY);
    }

    #[test]
    fn auto_schedule_and_home_away_assist_stay_off_whenever_the_unit_reports_them_on() {
        let b = crate::thermostat::bridge::tests::test_bridge();
        for on in [false, true, true] {
            let reported = crate::fields! {"learning_mode" => on, "auto_away_enable" => on};
            b.store.merge("device.S", &reported, 0, 0, true);
            turn_off_own(&b);
            let dev = b.store.get("device.S").unwrap().value;
            assert!(!truthy(dev.get("learning_mode")) && !truthy(dev.get("auto_away_enable")), "{dev:?}");
        }
    }

    #[test]
    fn the_simulated_terminals_are_the_ones_nlclient_last_saw() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.config");
        assert!(wire(Equipment::Heat, None, &path).is_err(), "no settings yet");
        std::fs::write(&path, "<settings>\n  <s key=\"hvac_pins\" value=\"0\"/>\n</settings>\n").unwrap();
        for equipment in [Equipment::Heat, Equipment::Cool, Equipment::HeatCool] {
            for star in [None, Some(Star::Humidifier), Some(Star::Dehumidifier), None] {
                wire(equipment, star, &path).unwrap();
                let b = std::fs::read(&path).unwrap();
                for (key, value) in equipment.wiring(star) {
                    assert_eq!(nlsettings::value(&b, key), Some(value.as_bytes()));
                }
                let stars = star.map_or(["", ""], Star::settings);
                for (key, value) in WIRING[2..].iter().zip(stars) {
                    assert_eq!(nlsettings::value(&b, key).unwrap_or_default(), value.as_bytes());
                }
            }
        }
    }

    #[test]
    fn the_units_own_terminals_are_kept_and_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.config");
        let stock = "<settings>\n  <s key=\"hvac_wires\" value=\"1,0,0,0,0,0,0,0,0,0,1,0,0\"/>\n</settings>\n";
        std::fs::write(&path, stock).unwrap();
        assert_eq!(own_wires(&path), None);
        withdraw(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), stock, "never a remote");
        for equipment in [Equipment::HeatCool, Equipment::Cool] {
            wire(equipment, Some(Star::Humidifier), &path).unwrap();
            assert_eq!(own_wires(&path).as_deref(), Some("1,0,0,0,0,0,0,0,0,0,1,0,0"));
        }
        withdraw(&path).unwrap();
        let b = std::fs::read(&path).unwrap();
        assert_eq!(nlsettings::value(&b, "hvac_wires"), Some(b"1,0,0,0,0,0,0,0,0,0,1,0,0".as_slice()));
        assert_eq!(nlsettings::value(&b, "hvac_pins"), None);
        assert_eq!(nlsettings::value(&b, "star_type"), None);
        assert_eq!(own_wires(&path), None);
    }

    #[test]
    fn a_humidifier_of_the_units_own_is_kept_too_beside_an_earlier_versions_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.config");
        let setting = |key: &str| {
            let b = std::fs::read(&path).unwrap();
            nlsettings::value(&b, key).map(|v| String::from_utf8_lossy(v).into_owned())
        };
        let text = "<settings>\n  <s key=\"hvac_wires\" value=\"1\"/>\n  <s key=\"star_type\" value=\"HUMIDIFIER\"/>\n</settings>\n";
        std::fs::write(&path, text).unwrap();
        std::fs::write(kept(&path), "0,1\n0011\n").unwrap();
        wire(Equipment::Heat, None, &path).unwrap();
        assert_eq!(setting("star_type").as_deref(), Some("HUMIDIFIER"), "a remote of no other device leaves it");
        wire(Equipment::Heat, Some(Star::Dehumidifier), &path).unwrap();
        assert_eq!(setting("star_type").as_deref(), Some("DEHUMIDIFIER"));
        assert_eq!(setting("dehumidifier_type").as_deref(), Some("STAND-ALONE"));
        assert_eq!(own_wires(&path).as_deref(), Some("0,1"));
        withdraw(&path).unwrap();
        assert_eq!(setting("hvac_wires").as_deref(), Some("0,1"));
        assert_eq!((setting("star_type").as_deref(), setting("dehumidifier_type")), (Some("HUMIDIFIER"), None));
    }

    #[test]
    fn a_status_expires_and_one_that_came_since_does_not() {
        let remote = Remote::default();
        remote.set(1, &Fields::new());
        assert!(!remote.expire());
        *remote.status.lock().unwrap() = Some((1, Duration::ZERO));
        assert_eq!(remote.status(), if boot_time() < EXPIRY { 1 } else { 0 });
        assert_eq!(remote.expire(), boot_time() >= EXPIRY);
    }

    #[test]
    fn a_status_is_its_equipment_and_action_by_name_and_number() {
        for (number, (name, status)) in STATUSES.iter().enumerate() {
            assert_eq!(parse(name), Ok(number));
            let Some((equipment, _)) = status else { continue };
            assert_eq!(name.split(' ').next(), Some(equipment.name()));
            assert_eq!(Equipment::stored(&crate::fields! {FIELD => equipment.name()}), *equipment);
        }
        assert!(parse("heat cooling").is_err());
        assert_eq!(Equipment::stored(&Fields::new()), Equipment::HeatCool);
    }

    #[test]
    fn only_other_equipment_changes_the_bucket() {
        let remote = Remote::default();
        assert_eq!(remote.status(), 0);
        let heating = parse("heat heating").unwrap();
        let change = remote.set(heating, &Fields::new()).unwrap();
        assert_eq!(change, crate::fields! {FIELD => "heat"});
        assert_eq!(remote.status(), heating);
        assert_eq!(remote.set(parse("heat idle").unwrap(), &change), None);
        assert_eq!(remote.set(0, &change), None, "none keeps the equipment");
    }
}
