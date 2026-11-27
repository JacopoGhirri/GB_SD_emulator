//! Headless GBA runner: loads a ROM, prints its header and runs it with checks.
//! All file and terminal I/O lives here; `gba-core` never touches the filesystem.
//!
//! Phase G2: `--frames`, `--max-instructions`, `--trace` and `--expect-reg` work; phase G5 adds
//! `--save` (load the battery backup before the run, write it atomically after). Every option
//! that needs a later phase exits with code 2 and a message naming that phase. The CLI never
//! prints made-up results.

mod image;
mod save;
mod wav;

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use gba_core::{BackupType, Bios, Cartridge, Gba, GbaConfig, CYCLES_PER_FRAME};

/// Exit codes. Distinct values make failures easy to tell apart in scripts and CI.
const EXIT_OK: u8 = 0;
const EXIT_FAILED: u8 = 1;
const EXIT_UNSUPPORTED: u8 = 2;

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

    /// Stop after this many video frames.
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
}

/// The first requested option that needs emulation, with the phase that will provide it.
/// Pure so it can be unit-tested; `None` means the request is just "print the header".
fn first_unsupported(args: &RunArgs) -> Option<(&'static str, &'static str)> {
    let checks: [(bool, &str, &str); 7] = [
        (args.bios.is_some(), "--bios", "G4"),
        (args.screenshot.is_some(), "--screenshot", "G6"),
        (args.compare.is_some(), "--compare", "G6"),
        (!args.screenshot_at.is_empty(), "--screenshot-at", "G6"),
        (!args.hash_at.is_empty(), "--hash-at", "G6"),
        (args.input.is_some(), "--input", "G8"),
        (args.wav.is_some(), "--wav", "G9"),
    ];
    checks
        .into_iter()
        .find(|(requested, _, _)| *requested)
        .map(|(_, option, phase)| (option, phase))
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
fn emulate(gba: &mut Gba, args: &RunArgs, check: Option<&RegCheck>) -> Result<u8, String> {
    let cycle_limit = args.frames.map(|f| f.saturating_mul(CYCLES_PER_FRAME));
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
    loop {
        if cycle_limit.is_some_and(|c| gba.cycles() >= c)
            || instruction_limit.is_some_and(|n| instructions >= n)
        {
            break;
        }
        let snapshot = gba.cpu_snapshot();
        if check.is_some() && snapshot.in_idle_loop() {
            idle = true;
            break;
        }
        if let Some(t) = trace.as_mut() {
            writeln!(t, "{}", snapshot.trace_line()).map_err(|e| format!("trace: {e}"))?;
        }
        gba.step();
        instructions += 1;
    }
    if let Some(t) = trace.as_mut() {
        t.flush().map_err(|e| format!("trace: {e}"))?;
    }
    let snapshot = gba.cpu_snapshot();
    println!(
        "Ran:          {instructions} instructions, {} cycles, stopped at PC {:08X}",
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

fn run(args: RunArgs) -> ExitCode {
    if let Some((option, phase)) = first_unsupported(&args) {
        eprintln!("{option} is not implemented until phase {phase}");
        return ExitCode::from(EXIT_UNSUPPORTED);
    }
    let check = match args.expect_reg.as_deref().map(parse_reg_check).transpose() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(EXIT_FAILED);
        }
    };
    let wants_run = args.trace.is_some() || check.is_some();
    if wants_run && args.frames.is_none() && args.max_instructions.is_none() {
        eprintln!("--trace and --expect-reg need a limit: --frames N or --max-instructions N");
        return ExitCode::from(EXIT_FAILED);
    }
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
    let mut gba = Gba::new(cart, GbaConfig { bios: Bios::Hle });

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
    if let Some(path) = &args.save {
        if let Err(e) = load_save(&mut gba, path) {
            eprintln!("{e}");
            return ExitCode::from(EXIT_FAILED);
        }
    }
    if args.frames.is_none() && args.max_instructions.is_none() {
        return ExitCode::from(EXIT_OK);
    }
    let code = match emulate(&mut gba, &args, check.as_ref()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e}");
            EXIT_FAILED
        }
    };
    for warning in gba.take_warnings() {
        println!("warning: {warning}");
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
    fn plain_run_asks_for_nothing_unsupported() {
        assert_eq!(first_unsupported(&args(&[])), None);
        let g2 = args(&[
            "--frames",
            "1",
            "--max-instructions",
            "5",
            "--trace",
            "t.log",
            "--expect-reg",
            "r12=0",
        ]);
        assert_eq!(first_unsupported(&g2), None);
        assert_eq!(first_unsupported(&args(&["--save", "s.sav"])), None);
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

    #[test]
    fn every_emulation_option_is_reported_with_its_phase() {
        let cases: [(&[&str], &str, &str); 7] = [
            (&["--bios", "b.bin"], "--bios", "G4"),
            (&["--screenshot", "o.png"], "--screenshot", "G6"),
            (&["--compare", "r.png"], "--compare", "G6"),
            (&["--screenshot-at", "1,2"], "--screenshot-at", "G6"),
            (&["--hash-at", "1,2"], "--hash-at", "G6"),
            (&["--input", "i.txt"], "--input", "G8"),
            (&["--wav", "o.wav"], "--wav", "G9"),
        ];
        for (extra, option, phase) in cases {
            assert_eq!(first_unsupported(&args(extra)), Some((option, phase)));
        }
    }
}
