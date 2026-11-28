//! Headless GBA runner: loads a ROM, prints its header and runs it with checks.
//! All file and terminal I/O lives here; `gba-core` never touches the filesystem.
//!
//! Phase G2: `--frames`, `--max-instructions`, `--trace` and `--expect-reg` work; phase G5 adds
//! `--save` (load the battery backup before the run, write it atomically after); phase G6 adds
//! screenshots, `--compare`, frame hashes and the debug dumps (`dump.rs`); phase G8 adds `--input`
//! (replay an input script recorded with `gb-sdl --record`); phase G9 adds `--wav` (the audio of
//! the run as a 48 kHz 16-bit stereo WAV); phase G10 adds `--rtc-base` / `--rtc-offset` (the
//! cartridge clock's start time). The CLI never prints made-up results.

mod dump;
mod image;
mod save;
mod wav;

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use gba_core::input_script::InputScript;
use gba_core::{BackupType, Bios, Cartridge, Gba, GbaConfig};

/// Exit codes. Distinct values make failures easy to tell apart in scripts and CI.
const EXIT_OK: u8 = 0;
const EXIT_FAILED: u8 = 1;
/// Sample rate of `--wav` files.
const WAV_RATE: u32 = 48_000;

#[derive(Parser)]
#[command(
    name = "gba-cli",
    version,
    about = "Headless Game Boy Advance runner for tests and tracing"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Load a ROM, print its header, and optionally run it with checks.
    Run(RunArgs),
}

#[derive(Args)]
struct RunArgs {
    /// Path to a .gba ROM file.
    rom: PathBuf,

    /// Stop after this many video frames (a frame ends when VBlank starts).
    #[arg(long, value_name = "N")]
    frames: Option<u64>,

    /// Stop after this many CPU instructions.
    #[arg(long, value_name = "N")]
    max_instructions: Option<u64>,

    /// Write the final framebuffer to this PNG file.
    #[arg(long, value_name = "FILE")]
    screenshot: Option<PathBuf>,

    /// Compare the final framebuffer with this reference PNG. Exit non-zero on any difference.
    #[arg(long, value_name = "FILE")]
    compare: Option<PathBuf>,

    /// Write one line per instruction (all registers of the current mode, CPSR, opcode).
    #[arg(long, value_name = "FILE")]
    trace: Option<PathBuf>,

    /// Stop at the ROM's final idle loop (`b .`) and exit 0 only if the register has this value
    /// there, e.g. r12=0. A run that never reaches the idle loop fails.
    #[arg(long, value_name = "rN=VALUE")]
    expect_reg: Option<String>,

    /// Replay button presses from an input script.
    #[arg(long, value_name = "FILE")]
    input: Option<PathBuf>,

    /// Print the framebuffer hash after each of these frame counts (comma-separated).
    #[arg(long, value_name = "N,N,...", value_delimiter = ',')]
    hash_at: Vec<u64>,

    /// Write a PNG after each of these frame counts (comma-separated) into --screenshot-dir.
    #[arg(long, value_name = "N,N,...", value_delimiter = ',')]
    screenshot_at: Vec<u64>,

    /// Directory for --screenshot-at PNGs, named frame-<N>.png.
    #[arg(long, value_name = "DIR")]
    screenshot_dir: Option<PathBuf>,

    /// Write the audio produced during the run to a 16-bit stereo WAV file.
    #[arg(long, value_name = "FILE")]
    wav: Option<PathBuf>,

    /// Run a real BIOS image instead of the high-level emulation.
    #[arg(long, value_name = "FILE")]
    bios: Option<PathBuf>,

    /// Load the battery backup from this file before running and write it after.
    #[arg(long, value_name = "FILE")]
    save: Option<PathBuf>,

    /// Start the cartridge clock at this Unix time (seconds) instead of the fixed default
    /// 2000-01-01 00:00:00 UTC. The run stays deterministic: the value is the only time input.
    #[arg(long, value_name = "UNIX_SECONDS", allow_hyphen_values = true)]
    rtc_base: Option<i64>,

    /// The clock offset a game set in an earlier session (the `offset_seconds` of a gb-sdl `.rtc`
    /// file).
    #[arg(long, value_name = "SECONDS", allow_hyphen_values = true)]
    rtc_offset: Option<i64>,

    /// After the run, write each background layer alone (bg0-3.png, transparent = magenta), the
    /// OBJ layer (obj.png, and obj_prio0-3.png per priority), the OBJ window region (objwin.png)
    /// and the final frame (composite.png) into this directory.
    #[arg(long, value_name = "DIR")]
    dump_layers: Option<PathBuf>,

    /// After the run, write all of VRAM as a tile atlas PNG (32 tiles per row).
    #[arg(long, value_name = "FILE")]
    dump_tiles: Option<PathBuf>,

    /// Palette for --dump-tiles: 0-15 BG palettes, 16-31 OBJ palettes (4 bpp); at 8 bpp, 0-15 =
    /// BG palette, 16-31 = OBJ palette.
    #[arg(long, value_name = "N", default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..32))]
    palette: u8,

    /// Colour depth for --dump-tiles.
    #[arg(long, value_name = "4|8", default_value_t = 4, value_parser = parse_bpp)]
    bpp: u8,

    /// After the run, write the whole tile map of BG N (unscrolled) as a PNG, e.g. 2=map.png.
    /// Repeatable.
    #[arg(long, value_name = "N=FILE")]
    dump_bgmap: Vec<String>,

    /// After the run, write the 512 palette colours (16 per row, BG then OBJ) as a PNG.
    #[arg(long, value_name = "FILE")]
    dump_palette: Option<PathBuf>,

    /// After the run, print the 128 OAM entries decoded and the 32 rotation/scaling groups.
    #[arg(long)]
    dump_oam: bool,

    /// After the run, print every I/O register by name.
    #[arg(long)]
    dump_io: bool,

    /// After the run, print a hex dump of memory, e.g. 0x03000000:0x100.
    #[arg(long, value_name = "START:LEN")]
    dump_mem: Option<String>,
}

fn parse_bpp(text: &str) -> Result<u8, String> {
    match text {
        "4" => Ok(4),
        "8" => Ok(8),
        _ => Err(format!("--bpp is 4 or 8, got '{text}'")),
    }
}

fn backup_name(kind: BackupType) -> &'static str {
    match kind {
        BackupType::None => "none",
        BackupType::Sram => "SRAM (32 KiB)",
        BackupType::Flash64 => "Flash (64 KiB)",
        BackupType::Flash128 => "Flash (128 KiB)",
        BackupType::Eeprom => "EEPROM (512 B or 8 KiB)",
    }
}

/// A parsed `--expect-reg rN=VALUE`.
#[derive(Debug, PartialEq, Eq)]
struct RegCheck {
    reg: usize,
    value: u32,
}

/// Parse `r12=0`, `r7=0x1F`, `R0=42`. Pure so it can be unit-tested.
fn parse_reg_check(text: &str) -> Result<RegCheck, String> {
    let bad = || format!("--expect-reg wants rN=VALUE (N = 0..15), got '{text}'");
    let (name, value) = text.split_once('=').ok_or_else(bad)?;
    let digits = name
        .strip_prefix('r')
        .or_else(|| name.strip_prefix('R'))
        .ok_or_else(bad)?;
    let reg: usize = digits.parse().map_err(|_| bad())?;
    if reg > 15 {
        return Err(bad());
    }
    let value = match value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => value.parse(),
    }
    .map_err(|_| bad())?;
    Ok(RegCheck { reg, value })
}

/// Run the machine with the requested limits; returns the exit code.
fn emulate(
    gba: &mut Gba,
    args: &RunArgs,
    check: Option<&RegCheck>,
    script: Option<&InputScript>,
    audio: &mut Vec<f32>,
) -> Result<u8, String> {
    let frame_limit = args.frames;
    let instruction_limit = args.max_instructions;
    let mut trace = match &args.trace {
        Some(path) => {
            Some(BufWriter::new(File::create(path).map_err(|e| {
                format!("cannot create {}: {e}", path.display())
            })?))
        }
        None => None,
    };
    let mut instructions = 0u64;
    let mut idle = false;
    let start_frames = gba.frames();
    let mut frames_seen = 0u64;
    // The frame whose buttons are currently set (scripts set buttons before a frame runs).
    let mut keys_for: Option<u64> = None;
    loop {
        // Per-frame outputs, once for each frame that has just completed.
        let done = gba.frames() - start_frames;
        while frames_seen < done {
            frames_seen += 1;
            frame_outputs(gba, args, frames_seen)?;
            // Drained every frame: the core keeps at most one second.
            if args.wav.is_some() {
                gba.drain_audio(audio);
            }
        }
        if let Some(script) = script {
            if keys_for != Some(done) {
                gba.set_keys(script.keys_at(done));
                keys_for = Some(done);
            }
        }
        if frame_limit.is_some_and(|f| done >= f)
            || instruction_limit.is_some_and(|n| instructions >= n)
        {
            break;
        }
        // The snapshot is only needed for the idle-loop check and the trace; skipping it keeps
        // plain runs (the performance measurement) close to the frontend's `run_frame`.
        if check.is_some() || trace.is_some() {
            let snapshot = gba.cpu_snapshot();
            if check.is_some() && snapshot.in_idle_loop() {
                idle = true;
                break;
            }
            if let Some(t) = trace.as_mut() {
                writeln!(t, "{}", snapshot.trace_line()).map_err(|e| format!("trace: {e}"))?;
            }
        }
        gba.step();
        instructions += 1;
    }
    if let Some(t) = trace.as_mut() {
        t.flush().map_err(|e| format!("trace: {e}"))?;
    }
    if args.wav.is_some() {
        gba.drain_audio(audio);
    }
    let snapshot = gba.cpu_snapshot();
    println!(
        "Ran:          {instructions} instructions, {frames_seen} frames, {} cycles, stopped at PC {:08X}",
        gba.cycles(),
        snapshot.regs[15]
    );
    let Some(check) = check else {
        return Ok(EXIT_OK);
    };
    let got = snapshot.regs[check.reg];
    if !idle {
        println!(
            "FAIL: never reached the idle loop (r{} = {got:#X}, wanted {:#X})",
            check.reg, check.value
        );
        return Ok(EXIT_FAILED);
    }
    if got != check.value {
        println!(
            "FAIL: r{} = {got:#X} ({got}) at the idle loop, wanted {:#X}",
            check.reg, check.value
        );
        return Ok(EXIT_FAILED);
    }
    println!("PASS: r{} = {got:#X} at the idle loop", check.reg);
    Ok(EXIT_OK)
}

/// `--hash-at` and `--screenshot-at` for frame number `done` (counted from 1).
fn frame_outputs(gba: &Gba, args: &RunArgs, done: u64) -> Result<(), String> {
    if args.hash_at.contains(&done) {
        println!("frame {done}: hash {:016x}", gba.framebuffer_hash());
    }
    if let (true, Some(dir)) = (args.screenshot_at.contains(&done), &args.screenshot_dir) {
        let path = dir.join(format!("frame-{done}.png"));
        image::write_png(&path, gba.framebuffer())
            .map_err(|e| format!("writing {}: {e}", path.display()))?;
        println!("screenshot written to {}", path.display());
    }
    Ok(())
}

/// Screenshot, comparison and dumps after the run; returns the exit status to merge.
fn final_outputs(gba: &Gba, args: &RunArgs, dumps: &dump::DumpRequest) -> u8 {
    let mut status = EXIT_OK;
    if let Some(path) = &args.screenshot {
        match image::write_png(path, gba.framebuffer()) {
            Ok(()) => println!("screenshot written to {}", path.display()),
            Err(e) => {
                eprintln!("error: writing {}: {e}", path.display());
                status = EXIT_FAILED;
            }
        }
    }
    for e in dump::write_dumps(gba, dumps) {
        eprintln!("error: {e}");
        status = EXIT_FAILED;
    }
    if let Some(path) = &args.compare {
        match image::compare_with_png(path, gba.framebuffer()) {
            Ok(0) => println!("compare passed: final frame matches {}", path.display()),
            Ok(n) => {
                eprintln!("compare FAILED: {n} pixels differ from {}", path.display());
                status = EXIT_FAILED;
            }
            Err(e) => {
                eprintln!("error: comparing with {}: {e}", path.display());
                status = EXIT_FAILED;
            }
        }
    }
    status
}

/// The dump options, parsed (pure, so it can be unit-tested).
fn dump_request(args: &RunArgs) -> Result<dump::DumpRequest, String> {
    Ok(dump::DumpRequest {
        layers_dir: args.dump_layers.clone(),
        tiles: args.dump_tiles.clone(),
        tiles_palette: usize::from(args.palette),
        tiles_bpp8: args.bpp == 8,
        bgmaps: args
            .dump_bgmap
            .iter()
            .map(|t| dump::parse_bgmap(t))
            .collect::<Result<_, _>>()?,
        palette: args.dump_palette.clone(),
        oam: args.dump_oam,
        io: args.dump_io,
        mem: args
            .dump_mem
            .as_deref()
            .map(dump::parse_mem_range)
            .transpose()?,
    })
}

fn run(args: RunArgs) -> ExitCode {
    let check = match args.expect_reg.as_deref().map(parse_reg_check).transpose() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(EXIT_FAILED);
        }
    };
    let dumps = match dump_request(&args) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(EXIT_FAILED);
        }
    };
    if !args.screenshot_at.is_empty() && args.screenshot_dir.is_none() {
        eprintln!("--screenshot-at needs --screenshot-dir");
        return ExitCode::from(EXIT_FAILED);
    }
    let wants_run = args.trace.is_some()
        || args.input.is_some()
        || check.is_some()
        || args.screenshot.is_some()
        || args.compare.is_some()
        || !args.hash_at.is_empty()
        || !args.screenshot_at.is_empty()
        || args.wav.is_some();
    if wants_run && args.frames.is_none() && args.max_instructions.is_none() {
        eprintln!(
            "--trace, --input, --expect-reg, screenshots, --compare, hashes and --wav need a \
             limit: --frames N or --max-instructions N"
        );
        return ExitCode::from(EXIT_FAILED);
    }
    let script = match &args.input {
        Some(path) => match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| InputScript::parse(&text))
        {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("{}: {e}", path.display());
                return ExitCode::from(EXIT_FAILED);
            }
        },
        None => None,
    };
    let bytes = match std::fs::read(&args.rom) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("cannot read {}: {e}", args.rom.display());
            return ExitCode::from(EXIT_FAILED);
        }
    };
    let cart = match Cartridge::from_bytes(bytes) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}: {e}", args.rom.display());
            return ExitCode::from(EXIT_FAILED);
        }
    };
    let header = cart.header().clone();
    let rom_size = cart.rom().len();
    let backup = cart.backup_type();
    let bios = match &args.bios {
        Some(path) => match std::fs::read(path) {
            Ok(image) => Bios::Image(image),
            Err(e) => {
                eprintln!("cannot read {}: {e}", path.display());
                return ExitCode::from(EXIT_FAILED);
            }
        },
        None => Bios::Hle,
    };
    let mut gba = Gba::new(cart, GbaConfig { bios });
    if let Some(base) = args.rtc_base {
        gba.set_rtc_base(base);
    }
    if let Some(offset) = args.rtc_offset {
        gba.set_rtc_offset(offset);
    }
    gba.set_sample_rate(WAV_RATE);

    println!("ROM:          {}", args.rom.display());
    println!("Title:        {}", header.title);
    println!("Game code:    {}", header.game_code);
    println!("Maker code:   {}", header.maker_code);
    println!("Version:      {}", header.version);
    println!("ROM size:     {rom_size} bytes");
    println!(
        "Header check: {} (stored 0x{:02X})",
        if header.complement_ok { "OK" } else { "BAD" },
        header.complement
    );
    println!("Backup:       {}", backup_name(backup));
    for warning in gba.take_warnings() {
        println!("warning: {warning}");
    }
    if gba.rtc_offset() != args.rtc_offset.unwrap_or(0) {
        println!(
            "RTC offset:   {} s (the game set the clock)",
            gba.rtc_offset()
        );
    }
    if let Some(path) = &args.save {
        if let Err(e) = load_save(&mut gba, path) {
            eprintln!("{e}");
            return ExitCode::from(EXIT_FAILED);
        }
    }
    let mut code = EXIT_OK;
    let mut audio = Vec::new();
    if args.frames.is_some() || args.max_instructions.is_some() {
        match emulate(&mut gba, &args, check.as_ref(), script.as_ref(), &mut audio) {
            Ok(c) => code = c,
            Err(e) => {
                eprintln!("{e}");
                code = EXIT_FAILED;
            }
        }
    }
    if let Some(path) = &args.wav {
        let (peak, rms) = wav::level(&audio);
        match std::fs::write(path, wav::encode(&audio, WAV_RATE)) {
            Ok(()) => println!(
                "wav written to {}: {:.2} s, peak {peak:.3}, rms {rms:.4}",
                path.display(),
                audio.len() as f32 / 2.0 / WAV_RATE as f32
            ),
            Err(e) => {
                eprintln!("error: writing {}: {e}", path.display());
                code = EXIT_FAILED;
            }
        }
    }
    // Dumps also work without a run: they then show the post-boot state.
    code = code.max(final_outputs(&gba, &args, &dumps));
    for warning in gba.take_warnings() {
        println!("warning: {warning}");
    }
    if gba.rtc_offset() != args.rtc_offset.unwrap_or(0) {
        println!(
            "RTC offset:   {} s (the game set the clock)",
            gba.rtc_offset()
        );
    }
    if let Some(path) = &args.save {
        if let Err(e) = store_save(&gba, path) {
            eprintln!("{e}");
            return ExitCode::from(EXIT_FAILED);
        }
    }
    ExitCode::from(code)
}

/// Load `path` into the backup if it exists. A file of the wrong size is an error and is left
/// untouched (it is never overwritten by the run).
fn load_save(gba: &mut Gba, path: &std::path::Path) -> Result<(), String> {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("Save:         {} (new)", path.display());
            return Ok(());
        }
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    gba.load_save_data(&data)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    println!(
        "Save:         loaded {} bytes from {}",
        data.len(),
        path.display()
    );
    Ok(())
}

/// Write the backup atomically; nothing is written when there is nothing to save.
fn store_save(gba: &Gba, path: &std::path::Path) -> Result<(), String> {
    let Some(data) = gba.save_data() else {
        println!("Save:         nothing to save (no backup chip, or EEPROM never accessed)");
        return Ok(());
    };
    save::write_atomic(path, &data).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    println!(
        "Save:         wrote {} bytes to {}",
        data.len(),
        path.display()
    );
    Ok(())
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Run(args) => run(args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(extra: &[&str]) -> RunArgs {
        let mut argv = vec!["gba-cli", "run", "x.gba"];
        argv.extend_from_slice(extra);
        match Cli::try_parse_from(argv).unwrap().command {
            Command::Run(a) => a,
        }
    }

    #[test]
    fn every_option_parses() {
        let a = args(&[
            "--frames",
            "1",
            "--max-instructions",
            "5",
            "--trace",
            "t.log",
            "--expect-reg",
            "r12=0",
            "--save",
            "s.sav",
            "--bios",
            "b.bin",
            "--screenshot",
            "o.png",
            "--compare",
            "r.png",
            "--hash-at",
            "1,2",
            "--screenshot-at",
            "3",
            "--dump-layers",
            "d",
            "--dump-tiles",
            "t.png",
            "--dump-bgmap",
            "0=m.png",
            "--dump-palette",
            "p.png",
            "--dump-io",
            "--dump-oam",
            "--dump-mem",
            "0:4",
            "--wav",
            "o.wav",
        ]);
        assert_eq!(a.frames, Some(1));
        assert_eq!(a.hash_at, [1, 2]);
        assert_eq!(a.wav, Some(PathBuf::from("o.wav")));
    }

    #[test]
    fn dump_options_parse() {
        let a = args(&[
            "--dump-bgmap",
            "1=a.png",
            "--dump-bgmap",
            "3=b.png",
            "--dump-mem",
            "0x02000000:16",
            "--palette",
            "17",
            "--bpp",
            "8",
        ]);
        let d = dump_request(&a).unwrap();
        assert_eq!(d.bgmaps.len(), 2);
        assert_eq!(d.bgmaps[1].bg, 3);
        assert_eq!(d.mem.map(|m| m.start), Some(0x0200_0000));
        assert!(d.tiles_bpp8);
        assert_eq!(d.tiles_palette, 17);
        assert!(dump_request(&args(&["--dump-bgmap", "9=x.png"])).is_err());
        let argv = ["gba-cli", "run", "x.gba", "--bpp", "2"];
        assert!(Cli::try_parse_from(argv).is_err());
        let argv = ["gba-cli", "run", "x.gba", "--palette", "32"];
        assert!(Cli::try_parse_from(argv).is_err());
    }

    #[test]
    fn reg_check_parsing() {
        assert_eq!(parse_reg_check("r12=0"), Ok(RegCheck { reg: 12, value: 0 }));
        assert_eq!(
            parse_reg_check("R7=0x1f"),
            Ok(RegCheck {
                reg: 7,
                value: 0x1F
            })
        );
        assert_eq!(
            parse_reg_check("r15=4294967295"),
            Ok(RegCheck {
                reg: 15,
                value: u32::MAX
            })
        );
        for bad in ["r16=0", "x1=0", "r1", "r1=", "r1=0xZZ", "r=1", "r1=-1"] {
            assert!(parse_reg_check(bad).is_err(), "{bad}");
        }
    }
}
