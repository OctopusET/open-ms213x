// SPDX-License-Identifier: GPL-2.0-only

#![forbid(unsafe_code)]

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use libre213x_harness::{runner, suites};

#[derive(Debug, Parser)]
#[command(
    name = "ms213x-emu",
    about = "8051 CPU emulator, MS213x/MS213xS peripheral models, and offline firmware regression runner"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run a code image with optional model/host script and register tracing.
    Run(Box<runner::RunArgs>),
    /// Cross-check the banked 8051 core against ucsim_51 (`s51`).
    XcheckBanked(runner::XcheckBankedArgs),
    /// Flat MS2131 boot, USB, HID, 5-mode golden parity, and s51 CRT guard suite.
    M1(suites::m1::M1Args),
    /// Flat MS2131 HDMI RX, EDID, ms213xtool::proto decoder compat, and preemption suite.
    M2(suites::m2::M2Args),
    /// Flat MS2130/MS2131 MJPEG, scaler, UAC/ACR/AUPLL, HDMI TX/DDC, and bring-up suite.
    M3(Box<suites::m3::M3Args>),
    /// Cross-target offline stress suite (lock, format, zlen, hotplug, loop EDID, HID).
    M4(suites::m4::M4Args),
    /// Banked S-series MS2130S/MS2131S and V3b OSD verification suite.
    M5(suites::m5::M5Args),
    /// End-to-end MSCF offline patching, HID 0xA0, RGB24 bypass, and UVC XU suite.
    Cfg(suites::cfg::CfgArgs),
    /// USB re-flashing, 0xFC HID-only mode, and P2.1 cold-boot suite.
    Flash(suites::flash::FlashArgs),
    /// MS2131S CJC8988 bit-banged I2C and P0.6 mic-jack debounce suite.
    Codec(suites::codec::CodecArgs),
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let res = match cli.cmd {
        Command::Run(args) => runner::run_cli(&args),
        Command::XcheckBanked(args) => runner::run_xcheck_banked(&args),
        Command::M1(args) => suites::m1::run(&args),
        Command::M2(args) => suites::m2::run(&args),
        Command::M3(args) => suites::m3::run(&args),
        Command::M4(args) => suites::m4::run(&args),
        Command::M5(args) => suites::m5::run(&args),
        Command::Cfg(args) => suites::cfg::run(&args),
        Command::Flash(args) => suites::flash::run(&args),
        Command::Codec(args) => suites::codec::run(&args),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
