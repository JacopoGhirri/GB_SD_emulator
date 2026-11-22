//! Headless GBA runner: loads a ROM, prints its header and (from later phases) runs it with checks.
//! All file and terminal I/O lives here; `gba-core` never touches the filesystem.
//!
//! Phase G0: only the header report exists. Every option that needs emulation exits with code 2
//! and a message naming the phase that provides it. The CLI never prints made-up results.

mod image;
mod wav;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use gba_core::{BackupType, Bios, Cartridge, Gba, GbaConfig};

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

    /// Exit 0 only if the register has this value at the end, e.g. r12=0.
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
    let checks: [(bool, &str, &str); 12] = [
        (args.frames.is_some(), "--frames", "G2"),
        (args.max_instructions.is_some(), "--max-instructions", "G2"),
        (args.trace.is_some(), "--trace", "G2"),
        (args.expect_reg.is_some(), "--expect-reg", "G2"),
        (args.bios.is_some(), "--bios", "G4"),
        (args.save.is_some(), "--save", "G5"),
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

fn run(args: RunArgs) -> ExitCode {
    if let Some((option, phase)) = first_unsupported(&args) {
        eprintln!("{option} is not implemented until phase {phase}");
        return ExitCode::from(EXIT_UNSUPPORTED);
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
    ExitCode::from(EXIT_OK)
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
    }

    #[test]
    fn every_emulation_option_is_reported_with_its_phase() {
        let cases: [(&[&str], &str, &str); 12] = [
            (&["--frames", "1"], "--frames", "G2"),
            (&["--max-instructions", "1"], "--max-instructions", "G2"),
            (&["--trace", "t.log"], "--trace", "G2"),
            (&["--expect-reg", "r12=0"], "--expect-reg", "G2"),
            (&["--bios", "b.bin"], "--bios", "G4"),
            (&["--save", "s.sav"], "--save", "G5"),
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
