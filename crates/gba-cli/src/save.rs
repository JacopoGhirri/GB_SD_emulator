//! Battery save files for `--save`. Copied from `gb-sdl/src/save.rs` (CLAUDE.md section 2: small
//! helpers are copied, not shared).
//!
//! Writes are atomic: data goes to `<file>.tmp` and is renamed over the real file, so a crash
//! mid-write leaves either the old or the new save, never a torn one.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Write `data` to `path` atomically, creating missing parent folders.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            fs::create_dir_all(dir)?;
        }
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_the_file_and_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("gba-cli-save-test-{}", std::process::id()));
        let path = dir.join("sub").join("g.sav");
        write_atomic(&path, &[1, 2, 3]).unwrap();
        write_atomic(&path, &[4, 5]).unwrap();
        assert_eq!(fs::read(&path).unwrap(), [4, 5]);
        assert!(!dir.join("sub").join("g.sav.tmp").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
