//! The places in nlclient's code that show the dial in half degrees, for the
//! theme preload to make tenths, and the weather in whole degrees, while stock_temperature_rounding is off
//! (platform/common/theme/tenths.h, which says what each becomes and holds
//! the same words). Found only where the code is, word for word, the code the
//! change was made for: another build keeps the stock dial.
use super::{arm::Arm, discovery, elf::Elf};

/// The ring's test of the setpoint before a turn (r7) and after it (r5): both
/// to the nearest half, differing. The branch on past it is any.
const CLICK: [u32; 7] = [0xe287_3901, 0xe285_7901, 0xe027_7003, 0xe3c7_7c7f, 0xe3c7_70ff, 0xe257_7000, 0x13a0_7001];
/// The start of the split of a temperature into whole degrees and a half.
const SPLIT: [u32; 10] = [
    0xe92d_4070,
    0xe350_0000,
    0xe59d_6010,
    0xe1a0_5003,
    0xe3a0_3000,
    0xe1a0_0001,
    0xe1a0_4002,
    0xe586_3000,
    0x1a00_000d,
    0xe1a0_0081,
];
/// The figures function keeping its caller's part, and testing it.
const PART: u32 = 0xe1a0_9002; // mov sb, r2
/// The "5" drawn beside the whole degrees: its character, put in the text.
const FIGURE: [u32; 3] = [0xe3a0_3035, 0xe1a0_0004, 0xe1cd_33b4];

/// The call of the split by the function writing a temperature as text (the
/// split at 6.5-14's place, checked), and TEXT_DIGIT on, its "5" or "0".
const TEXT: [u32; 3] = [0xe3a0_2000, 0xe28d_200c, 0xeb08_bd64];
const DIGIT: [u32; 3] = [0xe353_0000, 0x13a0_1035, 0x03a0_1030];
const TEXT_DIGIT: u32 = 0xe8;
/// The weather's call of that function, asking for whole degrees.
const WEATHER: [u32; 5] = [0xe3a0_3004, 0xe1a0_1000, 0xe58d_3000, 0xe1a0_0009, 0xe596_20c0];
/// Its shrinking of a text of four characters or more.
const FIT: [u32; 5] = [0xe1a0_0007, 0xe30c_1ccc, 0xebfc_d143, 0xe1a0_7000, 0xe30c_1ccc];

/// The places for the weather's temperature now.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Weather {
    pub text: u32,
    pub call: u32,
    pub fit: u32,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tenths {
    pub click: u32,
    pub split: u32,
    pub figure: u32,
}

/// Where in the function `words` are, if in one place.
fn place(arm: &Arm, function: u32, words: &[u32]) -> Option<u32> {
    let code = arm.full_code(function).ok()?;
    let mut places = code
        .windows(words.len())
        .filter(|w| w.iter().zip(words).all(|(i, &word)| i.word == word))
        .map(|w| w[0].address);
    places.next().filter(|_| places.next().is_none())
}

/// Where `function` draws its "5", if it does by the part it was given.
fn figure(arm: &Arm, function: u32) -> Option<u32> {
    let start = arm.full_code(function).ok()?;
    start.iter().take(8).any(|i| i.word == PART).then(|| place(arm, function, &FIGURE))?
}

/// All three places, or none: the click in the ring's events, the split and
/// the figure in functions the dial's figures call.
pub fn find(elf: &Elf, arm: &Arm, dial: &discovery::Dial) -> Option<Tenths> {
    let click = place(arm, dial.event, &CLICK)?;
    let figures = arm.full_code(dial.figures).ok()?;
    let called: std::collections::BTreeSet<u32> = figures
        .iter()
        .filter(|i| i.name == "bl")
        .filter_map(|i| i.ops.first()?.imm())
        .filter(|&address| elf.text(address))
        .collect();
    let starts = |address: u32| (0..).zip(&SPLIT).all(|(n, &word)| elf.read(address + 4 * n).ok() == Some(word));
    let split = discovery::unique(called.iter().copied().filter(|&a| starts(a)), "dial temperature split").ok()?;
    let figure = discovery::unique(called.iter().filter_map(|&a| figure(arm, a)), "dial half-degree figure").ok()?;
    Some(Tenths { click, split, figure })
}

/// The one place in the program's code where `words` are.
fn anywhere(elf: &Elf, words: &[u32]) -> Option<u32> {
    let text = elf.section(".text").ok()?;
    let wanted: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let mut places = elf
        .contents(text)
        .windows(wanted.len())
        .step_by(4)
        .zip((text.address..).step_by(4))
        .filter(|(bytes, _)| *bytes == wanted)
        .map(|(_, address)| address);
    places.next().filter(|_| places.next().is_none())
}

/// The weather's three places, or none, where the dial's `split` was found.
pub fn weather(elf: &Elf, split: u32) -> Option<Weather> {
    let (text, call, fit) = (anywhere(elf, &TEXT)?, anywhere(elf, &WEATHER)?, anywhere(elf, &FIT)?);
    let digit = (0..).zip(&DIGIT).all(|(n, &word)| elf.read(text + TEXT_DIGIT + 4 * n).ok() == Some(word));
    let calls = super::band::branch(text + 8, TEXT[2]) == Some(split);
    (digit && calls).then_some(Weather { text, call, fit })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The preload checks for, and replaces, the words found here.
    #[test]
    fn words_match_the_preload() {
        let header = include_str!(concat!(env!("UNFR0ZEN_ROOT"), "/platform/common/theme/tenths.h"));
        for (name, words) in [
            ("stock_click", &CLICK[..]),
            ("stock_split", &SPLIT),
            ("stock_figure", &FIGURE),
            ("stock_text", &TEXT),
            ("stock_digit", &DIGIT),
            ("stock_weather", &WEATHER),
            ("stock_fit", &FIT),
        ] {
            let (_, rest) = header.split_once(&format!("{name}[] = {{")).unwrap();
            let listed: Vec<u32> = rest
                .split_once('}')
                .unwrap()
                .0
                .split(',')
                .map(|word| u32::from_str_radix(word.trim().trim_start_matches("0x"), 16).unwrap())
                .collect();
            assert_eq!(listed, words, "{name}");
        }
    }

    /// The build the change was made for, where it is at hand.
    #[test]
    fn firmware_6_5_14_binds_every_place() {
        let firmware = std::env::var_os("NLCLIENT_FIRMWARE_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::Path::new(env!("UNFR0ZEN_ROOT")).join(".work/firmware"));
        let required = std::env::var_os("NLCLIENT_REQUIRE_FIRMWARE").is_some();
        let Ok(paths) = std::fs::read_dir(&firmware) else {
            assert!(!required, "{}: no firmware", firmware.display());
            return;
        };
        let mut found = false;
        for path in paths.map(|p| p.unwrap().path()).filter(|p| p.is_file()) {
            let stock = std::fs::read(&path).unwrap();
            if crate::shell::sha256_hex(&stock) != "3f1c68d3ab1a86dc3ea1807c7c0bd0e0e33475efb895d6cb17c5389bcabc94d2" {
                continue;
            }
            let text = String::from_utf8(super::super::theme::bindings(&stock).unwrap()).unwrap();
            for line in [
                "click_code 0x1defb8",
                "split_code 0x2ec514",
                "figure_code 0x1d0ccc",
                "text_code 0xbcf74",
                "weather_code 0x13dc94",
                "fit_code 0x13df04",
                "current_humidity 0xad898",
            ] {
                assert!(text.lines().any(|l| l == line), "{line}");
            }
            // humidity.h's places, from the method bound.
            let header = include_str!(concat!(env!("UNFR0ZEN_ROOT"), "/platform/common/theme/humidity.h"));
            let number = |text: &str| u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).unwrap();
            let place = |name: &str| {
                let (_, rest) = header.split_once(&format!("#define {name} ")).unwrap();
                number(rest.split_whitespace().next().unwrap())
            };
            let elf = Elf::parse(&stock).unwrap();
            let room = 0xad898 + place("ROOM");
            for (name, at) in [
                ("stock_room", room),
                ("stock_step_down", room + place("STEP_DOWN")),
                ("stock_step_up", room + place("STEP_UP")),
                ("stock_snap", room + place("SNAP")),
                ("stock_most", room + place("MOST")),
            ] {
                let (_, rest) = header.split_once(&format!("{name}[] = {{")).unwrap();
                let words = rest.split_once('}').unwrap().0.replace("/* cmp r3, #60 % */", "");
                for (i, word) in words.split(',').enumerate() {
                    assert_eq!(elf.read(at + 4 * i as u32).unwrap(), number(word), "{name} {i}");
                }
            }
            found = true;
        }
        assert!(found || !required, "no 6.5-14 nlclient");
    }
}
