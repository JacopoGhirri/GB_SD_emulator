//! Debug dumps (CLAUDE.md section 8, step 4): BG layers, BG maps, tile atlas, palette, I/O
//! registers and memory, written after the run. The images come from `gba-core`'s debug views,
//! which never change the machine.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use gba_core::{DebugImage, Gba, ObjAttrs, ObjMode};

use crate::image;

/// A parsed `--dump-bgmap N=FILE`.
#[derive(Debug, PartialEq, Eq)]
pub struct BgMapRequest {
    pub bg: usize,
    pub path: PathBuf,
}

/// Parse `2=map.png` (BG number 0-3, then the output file). Pure so it can be unit-tested.
pub fn parse_bgmap(text: &str) -> Result<BgMapRequest, String> {
    let bad = || format!("--dump-bgmap wants N=FILE with N = 0..3, got '{text}'");
    let (n, path) = text.split_once('=').ok_or_else(bad)?;
    let bg: usize = n.parse().map_err(|_| bad())?;
    if bg > 3 || path.is_empty() {
        return Err(bad());
    }
    Ok(BgMapRequest {
        bg,
        path: PathBuf::from(path),
    })
}

/// A parsed `--dump-mem START:LEN`.
#[derive(Debug, PartialEq, Eq)]
pub struct MemRange {
    pub start: u32,
    pub len: u32,
}

/// Longest `--dump-mem` range (a whole 256 KiB EWRAM), to keep the output bounded.
const MAX_DUMP_LEN: u32 = 256 * 1024;

fn parse_number(text: &str) -> Option<u32> {
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// Parse `0x03000000:0x100` (hex with 0x, or decimal). Pure so it can be unit-tested.
pub fn parse_mem_range(text: &str) -> Result<MemRange, String> {
    let bad = || format!("--dump-mem wants START:LEN (LEN 1..{MAX_DUMP_LEN:#x}), got '{text}'");
    let (start, len) = text.split_once(':').ok_or_else(bad)?;
    let start = parse_number(start).ok_or_else(bad)?;
    let len = parse_number(len).ok_or_else(bad)?;
    if len == 0 || len > MAX_DUMP_LEN || start.checked_add(len - 1).is_none() {
        return Err(bad());
    }
    Ok(MemRange { start, len })
}

/// Classic hex dump, 16 bytes per line, read with the side-effect-free `peek8`.
pub fn hex_dump(gba: &Gba, range: &MemRange) -> String {
    let mut out = String::new();
    for line_start in (0..range.len).step_by(16) {
        let addr = range.start + line_start;
        let _ = write!(out, "{addr:08X}:");
        for i in 0..16.min(range.len - line_start) {
            let _ = write!(out, " {:02X}", gba.peek8(addr + i));
        }
        out.push('\n');
    }
    out
}

/// Every I/O register by name. Write-only registers show their last written value.
pub fn io_table(gba: &Gba) -> String {
    let mut out = String::new();
    for (reg, value) in gba.debug_io() {
        let digits = (reg.size.min(4) * 2) as usize;
        let access = match (reg.readable, reg.write_mask != 0) {
            (true, true) => "R/W",
            (true, false) => "R",
            _ => "W",
        };
        let _ = writeln!(
            out,
            "{:08X} {:<12} {access:<3} {value:0digits$X}",
            0x0400_0000 + reg.addr,
            reg.name,
        );
    }
    out
}

/// The decoded OAM, one object per line, then the rotation/scaling groups (PA-PD as signed 8.8
/// in hex). Objects that are not displayed are marked; pure so it can be unit-tested.
pub fn oam_table(objs: &[ObjAttrs], groups: &[[i32; 4]]) -> String {
    let mut out = String::from("OBJ   X    Y   SIZE   MODE  AFFINE    BPP TILE PRI PAL MOS\n");
    for o in objs {
        let size = match o.dimensions() {
            Some((w, h)) => format!("{w}x{h}"),
            None => "shape3".to_string(),
        };
        let mode = match o.mode {
            ObjMode::Normal => "norm",
            ObjMode::SemiTransparent => "semi",
            ObjMode::Window => "win",
            ObjMode::Prohibited => "prohib",
        };
        let transform = if o.affine {
            format!("g{:<2}{}", o.group, if o.double { " dbl" } else { "" })
        } else {
            format!(
                "{}{}",
                if o.hflip { "H" } else { "-" },
                if o.vflip { "V" } else { "-" }
            )
        };
        let _ = write!(
            out,
            "{:3} {:4} {:4} {size:<6} {mode:<6}{transform:<9} {:>3} {:4} {:3} {:3} {:>3}",
            o.index,
            o.screen_x(),
            o.screen_y(),
            if o.bpp8 { 8 } else { 4 },
            o.tile,
            o.priority,
            o.palette,
            if o.mosaic { "yes" } else { "-" },
        );
        if !o.displayed() {
            out.push_str("  (hidden)");
        }
        out.push('\n');
    }
    out.push_str("GROUP    PA     PB     PC     PD\n");
    for (g, p) in groups.iter().enumerate() {
        let _ = writeln!(
            out,
            "{g:5} {:>6} {:>6} {:>6} {:>6}",
            hex16(p[0]),
            hex16(p[1]),
            hex16(p[2]),
            hex16(p[3])
        );
    }
    out
}

fn hex16(v: i32) -> String {
    format!("{:04X}", v as u16)
}

/// Write `img` scaled up by `scale` (each pixel a square).
fn write_scaled(path: &Path, img: &DebugImage, scale: usize) -> Result<(), String> {
    let (w, h) = (img.width * scale, img.height * scale);
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            pixels.push(img.pixels[(y / scale) * img.width + x / scale]);
        }
    }
    image::write_png_sized(path, &pixels, w, h)
}

fn write_image(path: &Path, img: &DebugImage) -> Result<(), String> {
    image::write_png_sized(path, &img.pixels, img.width, img.height)
}

/// What to dump; built from the command line.
#[derive(Default)]
pub struct DumpRequest {
    pub layers_dir: Option<PathBuf>,
    pub tiles: Option<PathBuf>,
    pub tiles_palette: usize,
    pub tiles_bpp8: bool,
    pub bgmaps: Vec<BgMapRequest>,
    pub palette: Option<PathBuf>,
    pub oam: bool,
    pub io: bool,
    pub mem: Option<MemRange>,
}

/// Write every requested dump; returns the error messages (empty = all written).
pub fn write_dumps(gba: &Gba, req: &DumpRequest) -> Vec<String> {
    let mut errors = Vec::new();
    let mut report = |what: &str, path: &Path, result: Result<(), String>| match result {
        Ok(()) => println!("{what} written to {}", path.display()),
        Err(e) => errors.push(format!("writing {}: {e}", path.display())),
    };
    if let Some(dir) = &req.layers_dir {
        if let Err(e) = std::fs::create_dir_all(dir) {
            report("layers", dir, Err(e.to_string()));
        } else {
            for bg in 0..4 {
                match gba.debug_layer(bg) {
                    Some(img) => {
                        let path = dir.join(format!("bg{bg}.png"));
                        let r = write_image(&path, &img);
                        report(&format!("BG{bg} layer"), &path, r);
                    }
                    None => println!("BG{bg}: not present in this video mode"),
                }
            }
            let mut obj_images = vec![(
                "obj.png".to_string(),
                "OBJ layer".to_string(),
                gba.debug_obj_layer(None),
            )];
            for p in 0..4u8 {
                obj_images.push((
                    format!("obj_prio{p}.png"),
                    format!("OBJ priority {p}"),
                    gba.debug_obj_layer(Some(p)),
                ));
            }
            obj_images.push((
                "objwin.png".to_string(),
                "OBJ window".to_string(),
                gba.debug_obj_window(),
            ));
            for (file, what, img) in obj_images {
                let path = dir.join(file);
                let r = write_image(&path, &img);
                report(&what, &path, r);
            }
            let path = dir.join("composite.png");
            let r = image::write_png(&path, gba.framebuffer());
            report("composite", &path, r);
        }
    }
    if let Some(path) = &req.tiles {
        let img = gba.debug_tiles(req.tiles_palette, req.tiles_bpp8);
        report("tile atlas", path, write_image(path, &img));
    }
    for map in &req.bgmaps {
        match gba.debug_bg_map(map.bg) {
            Some(img) => report(
                &format!("BG{} map", map.bg),
                &map.path,
                write_image(&map.path, &img),
            ),
            None => report(
                &format!("BG{} map", map.bg),
                &map.path,
                Err("this video mode has no tile map for it (absent or bitmap)".into()),
            ),
        }
    }
    if let Some(path) = &req.palette {
        // 8x8 pixels per colour: 128x256.
        report("palette", path, write_scaled(path, &gba.debug_palette(), 8));
    }
    if req.oam {
        print!(
            "{}",
            oam_table(&gba.debug_oam(), &gba.debug_affine_groups())
        );
    }
    if req.io {
        print!("{}", io_table(gba));
    }
    if let Some(range) = &req.mem {
        print!("{}", hex_dump(gba, range));
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgmap_parsing() {
        assert_eq!(
            parse_bgmap("2=map.png"),
            Ok(BgMapRequest {
                bg: 2,
                path: PathBuf::from("map.png")
            })
        );
        for bad in ["4=x.png", "x.png", "1=", "a=b", "-1=x"] {
            assert!(parse_bgmap(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn mem_range_parsing() {
        assert_eq!(
            parse_mem_range("0x03000000:0x100"),
            Ok(MemRange {
                start: 0x0300_0000,
                len: 0x100
            })
        );
        assert_eq!(
            parse_mem_range("16:32"),
            Ok(MemRange { start: 16, len: 32 })
        );
        for bad in ["0x100", "0x0:0", "0xFFFFFFFF:2", "0:0x40001", "x:1", "1:y"] {
            assert!(parse_mem_range(bad).is_err(), "{bad}");
        }
    }

    fn blank_gba() -> Gba {
        let cart = gba_core::Cartridge::from_bytes(vec![0; 0x200]).unwrap();
        Gba::new(cart, gba_core::GbaConfig::default())
    }

    #[test]
    fn hex_dump_layout() {
        let gba = blank_gba();
        let text = hex_dump(
            &gba,
            &MemRange {
                start: 0x0300_0000,
                len: 20,
            },
        );
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("03000000: 00 00"));
        assert_eq!(lines[1], "03000010: 00 00 00 00");
    }

    #[test]
    fn oam_table_layout() {
        let objs = vec![
            // 16x16 affine double-size, group 3, at x 500 (-12), y 20, 8 bpp, tile 512.
            ObjAttrs::decode(
                0,
                20 | 1 << 8 | 1 << 9 | 1 << 13,
                500 | 3 << 9 | 1 << 14,
                512,
            ),
            // 8x8 hidden, h-flipped, semi-transparent, priority 2, palette 5.
            ObjAttrs::decode(1, 1 << 9 | 1 << 10, 7 | 1 << 12, 2 << 10 | 5 << 12),
        ];
        let text = oam_table(&objs, &[[0x100, -1, 0, 0x80]]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 5, "{text}");
        assert!(
            lines[1].starts_with("  0  -12   20 16x16  norm  g3  dbl     8  512"),
            "{text}"
        );
        assert!(lines[2].contains("8x8    semi  H-"), "{text}");
        assert!(lines[2].ends_with("(hidden)"), "{text}");
        assert_eq!(lines[4], "    0   0100   FFFF   0000   0080");
    }

    #[test]
    fn io_table_names_every_register() {
        let text = io_table(&blank_gba());
        assert!(text.contains("04000000 DISPCNT"));
        assert!(text.contains("04000020 BG2PA        W   0100"), "{text}");
        assert!(text.contains("04000130 KEYINPUT     R   03FF"));
        assert_eq!(text.lines().count(), gba_core::io::IO_REGISTERS.len());
    }
}
