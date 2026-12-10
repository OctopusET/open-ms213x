// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use ms213x_fwtool::{check_static, mkimage, osd};

#[derive(Debug, Parser)]
#[command(
    name = "ms213x-fwtool",
    about = "MS213x image packing, OSD generation, and 8051 static audit tool"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Pack or roundtrip-verify a V2/V3/V3b `3C C3` flash container.
    Mkimage(Box<mkimage::MkimageArgs>),
    /// Run static binary, map, ISR/OSEG, MSCF, EDID, and container checks.
    CheckStatic(check_static::CheckStaticArgs),
    /// Generate the 260x77 4bpp grayscale no-signal OSD bitmap (10,010 B).
    GenOsdLogo(osd::GenOsdLogoArgs),
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let res = match cli.cmd {
        Command::Mkimage(args) => mkimage::run_cli(*args),
        Command::CheckStatic(args) => check_static::run_cli(args),
        Command::GenOsdLogo(args) => osd::run_cli(args),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
