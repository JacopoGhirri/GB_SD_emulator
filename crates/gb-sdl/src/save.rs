//! Battery save files: `<rom>.sav` beside the ROM (decision: simplest to find and back up; the
//! Steam Deck launches with an explicit ROM path so the directory is writable in practice).
//!
//! Writes are atomic: data goes to `<rom>.sav.tmp` and is renamed over the real file, so a
//! crash or power loss mid-write leaves either the old or the new save, never a torn one.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::console::Console;

/// How often a changed save is flushed while playing.
pub const FLUSH_INTERVAL: Duration = Duration::from_secs(30);

/// Write `data` to `path` atomically. Missing parent folders (`saves/`) are created here, so
/// they appear only when the first file is written.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Seconds to add to a loaded RTC. Zero if the save has no timestamp or the clock went backwards.
pub fn elapsed_since(saved: u64, now: u64) -> u64 {
    if saved == 0 {
        0
    } else {
        now.saturating_sub(saved)
    }
}

/// Owns the save file of the running game.
pub struct SaveFile {
    path: PathBuf,
    enabled: bool,
    has_rtc: bool,
    last_written: Vec<u8>,
    last_flush: Instant,
    /// A write failed: try again at the next flush even if the console reports no new change.
    retry: bool,
}

impl SaveFile {
    /// A save file that never reads or writes anything. Used while recording an input script:
    /// the recording must start from a fresh boot so that a headless replay (which loads no
    /// save) reproduces it exactly, and a recording session must not overwrite a real save.
    pub fn disabled(path: &Path) -> SaveFile {
        SaveFile {
            path: path.to_path_buf(),
            enabled: false,
            has_rtc: false,
            last_written: Vec::new(),
            last_flush: Instant::now(),
            retry: false,
        }
    }

    /// Load an existing save (if any) into the console. Problems are reported on stderr and never
    /// abort: a save of the wrong size, or one the console refuses, is moved to `<rom>.sav.bad`
    /// instead of being loaded or overwritten.
    pub fn open(path: &Path, console: &mut dyn Console) -> SaveFile {
        let enabled = console.has_battery();
        let mut file = SaveFile {
            path: path.to_path_buf(),
            enabled,
            has_rtc: console.has_rtc(),
            last_written: Vec::new(),
            last_flush: Instant::now(),
            retry: false,
        };
        if !enabled {
            return file;
        }
        match fs::read(&file.path) {
            Ok(data) => {
                if let Err(why) = console.check_save_size(data.len()) {
                    file.move_aside(&format!("has {} bytes, {why}", data.len()));
                } else if let Err(e) = console.load_save_data(&data) {
                    file.move_aside(&e);
                } else {
                    file.last_written = data;
                    if let Some(secs) = console.rtc_catch_up(unix_now()) {
                        eprintln!("RTC advanced by {secs} s of real time since the last session");
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => eprintln!("warning: cannot read {}: {e}", file.path.display()),
        }
        file
    }

    /// Rename an unusable save to `<rom>.sav.bad` so that the game's next save cannot destroy it.
    fn move_aside(&self, why: &str) {
        let bad = self.path.with_extension("sav.bad");
        eprintln!(
            "warning: {} {why}. Not loading it; moved to {}.",
            self.path.display(),
            bad.display()
        );
        if let Err(e) = fs::rename(&self.path, &bad) {
            eprintln!("warning: could not move the bad save aside: {e}");
        }
    }

    /// Write the save if it changed since the last write (`force` skips the 30 s timer).
    pub fn flush(&mut self, console: &mut dyn Console, force: bool) {
        if !self.enabled || (!force && self.last_flush.elapsed() < FLUSH_INTERVAL) {
            return;
        }
        self.last_flush = Instant::now();
        // Cheap check first: a GBA reports whether its backup chip was written at all.
        if !console.take_save_dirty() && !self.retry {
            return;
        }
        console.rtc_stamp(unix_now());
        let Some(mut data) = console.save_data() else {
            return;
        };
        // The timestamp changes on every call; only RAM or clock-register changes count.
        if self.same_as_last(&data) {
            return;
        }
        if let Err(e) = write_atomic(&self.path, &data) {
            eprintln!("error: could not write {}: {e}", self.path.display());
            self.retry = true;
            return;
        }
        self.retry = false;
        std::mem::swap(&mut self.last_written, &mut data);
    }

    /// Compare ignoring the RTC timestamp (last 8 bytes of a 48-byte footer).
    fn same_as_last(&self, data: &[u8]) -> bool {
        let n = data.len();
        if n != self.last_written.len() {
            return false;
        }
        // With an RTC the final 8 bytes are the timestamp. A running RTC changes its seconds
        // anyway, so ignoring the stamp loses nothing.
        let end = if self.has_rtc && n >= 8 { n - 8 } else { n };
        data[..end] == self.last_written[..end]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gb-sdl-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn write_creates_missing_folders_only_when_writing() {
        let dir = temp_dir("mkdir");
        assert!(!dir.join("saves").exists());
        write_atomic(&dir.join("saves/g.gb.sav"), b"x").unwrap();
        assert_eq!(fs::read(dir.join("saves/g.gb.sav")).unwrap(), b"x");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn atomic_write_replaces_file_and_leaves_no_tmp() {
        let dir = temp_dir("atomic");
        let p = dir.join("g.gb.sav");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two!").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two!");
        assert!(!dir.join("g.gb.sav.tmp").exists());
        let _ = fs::remove_dir_all(dir);
    }

    fn sram_console() -> Box<dyn Console> {
        let rom = crate::console::spin_rom(Some(b"SRAM_V113"));
        crate::console::open_console(Path::new("g.gba"), rom, None).unwrap()
    }

    #[test]
    fn a_gba_save_of_the_wrong_size_is_moved_aside_not_loaded() {
        let dir = temp_dir("gba-bad");
        let p = dir.join("g.gba.sav");
        // 48 bytes more than the chip: a Game Boy RTC footer would be tolerated, a GBA save is not.
        fs::write(&p, vec![7u8; 32 * 1024 + 48]).unwrap();
        let mut c = sram_console();
        let mut file = SaveFile::open(&p, c.as_mut());
        assert!(!p.exists(), "moved away");
        assert_eq!(
            fs::read(dir.join("g.gba.sav.bad")).unwrap().len(),
            32 * 1024 + 48
        );
        assert_eq!(
            c.save_data().unwrap()[0],
            0xFF,
            "not loaded: the chip is still blank"
        );
        // The next save goes to a fresh file; the bad one is never overwritten.
        file.flush(c.as_mut(), true);
        assert_eq!(fs::read(dir.join("g.gba.sav.bad")).unwrap()[0], 7);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_gba_save_of_the_right_size_loads_and_is_not_rewritten_unchanged() {
        let dir = temp_dir("gba-good");
        let p = dir.join("g.gba.sav");
        fs::write(&p, vec![0x42u8; 32 * 1024]).unwrap();
        let mut c = sram_console();
        let mut file = SaveFile::open(&p, c.as_mut());
        assert_eq!(c.save_data().unwrap(), vec![0x42u8; 32 * 1024]);
        let _ = c.take_save_dirty();
        fs::remove_file(&p).unwrap();
        // Nothing changed since loading: even a forced flush (quit) writes nothing.
        file.flush(c.as_mut(), true);
        assert!(!p.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn elapsed_time_handles_unknown_and_backwards_clock() {
        assert_eq!(elapsed_since(0, 5000), 0);
        assert_eq!(elapsed_since(1000, 1600), 600);
        assert_eq!(elapsed_since(2000, 1000), 0);
    }
}
