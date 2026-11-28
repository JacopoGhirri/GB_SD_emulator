//! The GBA cartridge clock's sidecar file, `<save>.rtc` beside the battery save (phase G10).
//!
//! The core shows `host time at launch + offset + emulated seconds`; the offset is what the game
//! changed by setting its clock, and it is the only thing that must survive between sessions
//! (a real cartridge's clock runs on while the console is off). Plain text, so it can be read
//! and edited by hand:
//!
//! ```text
//! gba-rtc 1
//! offset_seconds=-96
//! ```
//!
//! Unknown `key=value` lines are ignored, so a later version can add fields.

/// First line of the file: format name and version.
const HEADER: &str = "gba-rtc 1";
const OFFSET_KEY: &str = "offset_seconds";

pub fn format(offset_seconds: i64) -> String {
    format!("{HEADER}\n{OFFSET_KEY}={offset_seconds}\n")
}

/// The offset stored in `text`; the error says what is wrong with the file.
pub fn parse(text: &str) -> Result<i64, String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    match lines.next() {
        Some(HEADER) => {}
        Some(other) => return Err(format!("first line is '{other}', expected '{HEADER}'")),
        None => return Err("the file is empty".into()),
    }
    for line in lines {
        if let Some((key, value)) = line.split_once('=') {
            if key.trim() == OFFSET_KEY {
                return value
                    .trim()
                    .parse()
                    .map_err(|_| format!("'{}' is not a whole number of seconds", value.trim()));
            }
        }
    }
    Err(format!("no {OFFSET_KEY} line"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for offset in [0, -96, 1_234_567_890, i64::MIN, i64::MAX] {
            assert_eq!(parse(&format(offset)), Ok(offset));
        }
        assert_eq!(format(-96), "gba-rtc 1\noffset_seconds=-96\n");
    }

    #[test]
    fn tolerates_spaces_windows_newlines_and_unknown_keys() {
        assert_eq!(
            parse("gba-rtc 1\r\nfuture=1\r\n offset_seconds = 42 \r\n"),
            Ok(42)
        );
    }

    #[test]
    fn rejects_damaged_files() {
        assert!(parse("").is_err());
        assert!(parse("gba-rtc 2\noffset_seconds=1\n").is_err());
        assert!(parse("gba-rtc 1\n").is_err());
        assert!(parse("gba-rtc 1\noffset_seconds=ten\n").is_err());
        assert!(parse("gba-rtc 1\noffset_seconds=99999999999999999999\n").is_err());
    }
}
