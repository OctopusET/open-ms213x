// SPDX-License-Identifier: GPL-2.0-only

//! 256-opcode 8051 CPU core with `SFR 0xFF` code banking, timers, and 4-vector IRQ controller.

use std::collections::BTreeMap;

use crate::EmuError;

/// Instruction cycle counts for opcodes `0x00..=0xFF` (matches `emu/c51emu.py`).
const fn build_op_cycles() -> [u8; 256] {
    let mut c = [1u8; 256];
    let cyc2: &[u8] = &[
        0x02, 0x12, 0x22, 0x32, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x43, 0x53, 0x63,
        0x73, 0x75, 0x83, 0x93, 0x85, 0x90, 0xA3, 0xC0, 0xD0, 0xD5, 0xE0, 0xE2, 0xE3, 0xF0, 0xF2,
        0xF3, 0x72, 0x82, 0xA0, 0xB0, 0x92,
    ];
    let mut i = 0;
    while i < cyc2.len() {
        c[cyc2[i] as usize] = 2;
        i += 1;
    }
    let mut op = 0usize;
    while op < 256 {
        if (op & 0x0F) == 1
            || (op >= 0x86 && op < 0x90)
            || (op >= 0xA6 && op < 0xB0)
            || (op >= 0xB4 && op < 0xC0)
            || (op >= 0xD8 && op < 0xE0)
        {
            c[op] = 2;
        }
        op += 1;
    }
    c[0x84] = 4;
    c[0xA4] = 4;
    c
}

/// Cycle count lookup table for all 256 8051 opcodes.
pub const OP_CYCLES: [u8; 256] = build_op_cycles();

/// Byte length lookup table for all 256 MCS-51 opcodes.
#[rustfmt::skip]
pub const INSN_LEN: [u8; 256] = [
    1, 2, 3, 1, 1, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    3, 2, 3, 1, 1, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    3, 2, 1, 1, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    3, 2, 1, 1, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    2, 2, 2, 3, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    2, 2, 2, 3, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    2, 2, 2, 3, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    2, 2, 2, 1, 2, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    2, 2, 2, 1, 1, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    3, 2, 2, 1, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    2, 2, 2, 1, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3,
    2, 2, 2, 1, 1, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    2, 2, 2, 1, 1, 3, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2,
    1, 2, 1, 1, 1, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 2, 1, 1, 1, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
];

/// Returns true for core CPU SFRs that are never routed through peripheral hooks
/// (`SP`, `DPL`, `DPH`, `PSW`, `ACC`, `B`).
#[inline]
pub const fn is_std_sfr(addr: u8) -> bool {
    matches!(addr, 0x81 | 0x82 | 0x83 | 0xD0 | 0xE0 | 0xF0)
}

/// Bus hook interface for XDATA, SFR, and optional MOVC accesses from [`C51`].
pub trait Bus {
    fn xread(&mut self, cpu: &mut C51, addr: u16) -> u8 {
        cpu.x[usize::from(addr)]
    }

    fn xwrite(&mut self, cpu: &mut C51, addr: u16, val: u8) {
        cpu.x[usize::from(addr)] = val;
    }

    /// Return `Some(val)` to override an SFR read; `None` falls back to `cpu.sfr[addr]`.
    fn sfr_read(&mut self, cpu: &mut C51, addr: u8) -> Option<u8> {
        let _ = (cpu, addr);
        None
    }

    /// Notified after `cpu.sfr[addr]` (and `SFR 0xFF` bank switch, if banked) is updated.
    fn sfr_write(&mut self, cpu: &mut C51, addr: u8, val: u8) {
        let _ = (cpu, addr, val);
    }

    /// Optional hook for `MOVC A, @A+PC` / `MOVC A, @A+DPTR` telemetry (`run --movc`).
    fn on_movc(&mut self, cpu: &C51, addr: u16) {
        let _ = (cpu, addr);
    }
}

/// Default no-op bus implementing plain 64 KiB XDATA and SFR latches.
#[derive(Debug, Default, Clone, Copy)]
pub struct PlainBus;

impl Bus for PlainBus {}

/// Minimal 8051 core state (flat 64 KiB or `SFR 0xFF`-banked 32 KiB chunks).
#[derive(Debug, Clone)]
pub struct C51 {
    common: Box<[u8; 0x8000]>,
    upper: Box<[u8; 0x8000]>,
    banks: Option<Vec<Box<[u8; 0x8000]>>>,
    pub ram: [u8; 256],
    pub sfr: [u8; 256],
    pub x: Box<[u8; 65536]>,
    pub pc: u16,
    pub cur_pc: u16,
    pub cyc: u64,
    pub icount: u64,
    pub bank: u8,
    pub bank_writes: BTreeMap<u8, u64>,
    pub insvc: Vec<u8>,
    pub irq_log: Vec<(u64, u8, u16)>,
    pub timer_div: u64,
    pub movx_ri: u64,
}

impl C51 {
    /// Construct a reset 8051 CPU loaded with a flat (`<= 64 KiB`) or banked (`> 64 KiB`) image.
    pub fn new(code: &[u8]) -> Self {
        let mut common = Box::new([0xFFu8; 0x8000]);
        let mut upper = Box::new([0xFFu8; 0x8000]);
        let common_n = code.len().min(0x8000);
        common[..common_n].copy_from_slice(&code[..common_n]);

        let banks = if code.len() > 0x10000 {
            let mut list = Vec::new();
            let mut off = 0x8000usize;
            while off < code.len() {
                let mut chunk = Box::new([0xFFu8; 0x8000]);
                let end = (off + 0x8000).min(code.len());
                chunk[..(end - off)].copy_from_slice(&code[off..end]);
                list.push(chunk);
                off += 0x8000;
            }
            Some(list)
        } else {
            if code.len() > 0x8000 {
                let n = code.len() - 0x8000;
                upper[..n].copy_from_slice(&code[0x8000..]);
            }
            None
        };

        let mut sfr = [0u8; 256];
        sfr[0x81] = 0x07;
        sfr[0x80] = 0xFF;
        sfr[0x90] = 0xFF;
        sfr[0xA0] = 0xFF;
        sfr[0xB0] = 0xFF;

        Self {
            common,
            upper,
            banks,
            ram: [0u8; 256],
            sfr,
            x: Box::new([0u8; 65536]),
            pc: 0,
            cur_pc: 0,
            cyc: 0,
            icount: 0,
            bank: 0,
            bank_writes: BTreeMap::new(),
            insvc: Vec::new(),
            irq_log: Vec::new(),
            timer_div: 1,
            movx_ri: 0,
        }
    }

    /// True if loaded with a banked (`> 64 KiB`) code image.
    #[inline]
    pub fn is_banked(&self) -> bool {
        self.banks.is_some()
    }

    /// Number of 32 KiB upper banks (0 for flat images).
    #[inline]
    pub fn bank_count(&self) -> usize {
        self.banks.as_ref().map_or(0, Vec::len)
    }

    /// Access the raw 32 KiB slice for bank `idx` (if banked and in range).
    pub fn bank_slice(&self, idx: usize) -> Option<&[u8; 0x8000]> {
        self.banks.as_ref().and_then(|b| b.get(idx)).map(|b| &**b)
    }

    /// Read one byte from the active 64 KiB CODE view (common `0x0000..0x7FFF` or active bank).
    #[inline]
    pub fn read_code(&self, addr: u16) -> u8 {
        if addr < 0x8000 {
            self.common[usize::from(addr)]
        } else if let Some(ref banks) = self.banks {
            banks
                .get(usize::from(self.bank))
                .map_or(0xFF, |b| b[usize::from(addr & 0x7FFF)])
        } else {
            self.upper[usize::from(addr & 0x7FFF)]
        }
    }

    /// Switch the active upper code bank (`SFR 0xFF` write).
    #[inline]
    pub fn set_bank(&mut self, v: u8) {
        *self.bank_writes.entry(v).or_insert(0) += 1;
        self.bank = v;
    }

    /// Offset of `pc` in the linear code image under the current bank.
    #[inline]
    pub fn lin(&self, pc: u16) -> u32 {
        if pc < 0x8000 || self.banks.is_none() {
            u32::from(pc)
        } else {
            0x8000 * (u32::from(self.bank) + 1) + u32::from(pc - 0x8000)
        }
    }

    /// Recompute `PSW.P` (`0xD0` bit 0) from `ACC` (`0xE0`).
    #[inline]
    pub fn parity(&mut self) {
        let p = (self.sfr[0xE0].count_ones() & 1) as u8;
        self.sfr[0xD0] = (self.sfr[0xD0] & 0xFE) | p;
    }

    #[inline]
    fn rn(&self, n: u8) -> usize {
        usize::from((self.sfr[0xD0] & 0x18) + n)
    }

    #[inline]
    fn imm(&mut self) -> u8 {
        let v = self.read_code(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    #[inline]
    fn branch_rel(&mut self, rel: u8) {
        self.pc = self.pc.wrapping_add(i16::from(rel as i8) as u16);
    }

    #[inline]
    fn push_byte(&mut self, v: u8) {
        let sp = self.sfr[0x81].wrapping_add(1);
        self.sfr[0x81] = sp;
        self.ram[usize::from(sp)] = v;
    }

    #[inline]
    fn pop_byte(&mut self) -> u8 {
        let sp = self.sfr[0x81];
        self.sfr[0x81] = sp.wrapping_sub(1);
        self.ram[usize::from(sp)]
    }

    #[inline]
    fn rd<B: Bus>(&mut self, a: u8, bus: &mut B) -> u8 {
        if a < 0x80 {
            return self.ram[usize::from(a)];
        }
        if a == 0xD0 {
            self.parity();
        }
        if !is_std_sfr(a)
            && let Some(v) = bus.sfr_read(self, a)
        {
            return v;
        }
        self.sfr[usize::from(a)]
    }

    #[inline]
    fn wd<B: Bus>(&mut self, a: u8, v: u8, bus: &mut B) {
        if a < 0x80 {
            self.ram[usize::from(a)] = v;
        } else {
            self.sfr[usize::from(a)] = v;
            if a == 0xFF && self.banks.is_some() {
                self.set_bank(v);
            }
            if !is_std_sfr(a) {
                bus.sfr_write(self, a, v);
            }
        }
    }

    #[inline]
    fn rbit<B: Bus>(&mut self, b: u8, bus: &mut B) -> u8 {
        if b < 0x80 {
            (self.ram[usize::from(0x20 + (b >> 3))] >> (b & 7)) & 1
        } else {
            (self.rd(b & 0xF8, bus) >> (b & 7)) & 1
        }
    }

    #[inline]
    fn wbit<B: Bus>(&mut self, b: u8, v: bool, bus: &mut B) {
        let m = 1u8 << (b & 7);
        if b < 0x80 {
            let a = usize::from(0x20 + (b >> 3));
            if v {
                self.ram[a] |= m;
            } else {
                self.ram[a] &= !m;
            }
        } else {
            let a = b & 0xF8;
            if a == 0xD0 {
                self.parity();
            }
            // Read the latch, not the peripheral hook (matches 8051 RMW & c51emu.py).
            let o = self.sfr[usize::from(a)];
            self.wd(a, if v { o | m } else { o & !m }, bus);
        }
    }

    #[inline]
    fn get_mode<B: Bus>(&mut self, m: u8, bus: &mut B) -> u8 {
        match m {
            4 => self.imm(),
            5 => {
                let a = self.imm();
                self.rd(a, bus)
            }
            6 | 7 => {
                let ptr = self.ram[self.rn(m - 6)];
                self.ram[usize::from(ptr)]
            }
            _ => self.ram[self.rn(m - 8)],
        }
    }

    #[inline]
    fn alu_add(&mut self, b: u8, carry: u8) {
        let a = u16::from(self.sfr[0xE0]);
        let b16 = u16::from(b);
        let c16 = u16::from(carry);
        let r = a + b16 + c16;
        let mut psw = self.sfr[0xD0] & 0x3B;
        if r > 0xFF {
            psw |= 0x80;
        }
        if (a & 0x0F) + (b16 & 0x0F) + c16 > 0x0F {
            psw |= 0x40;
        }
        if (((a & 0x7F) + (b16 & 0x7F) + c16) > 0x7F) != (r > 0xFF) {
            psw |= 0x04;
        }
        self.sfr[0xD0] = psw;
        self.sfr[0xE0] = (r & 0xFF) as u8;
    }

    #[inline]
    fn alu_sub(&mut self, b: u8, borrow: u8) {
        let a = i16::from(self.sfr[0xE0]);
        let b16 = i16::from(b);
        let c16 = i16::from(borrow);
        let r = a - b16 - c16;
        let mut psw = self.sfr[0xD0] & 0x3B;
        if r < 0 {
            psw |= 0x80;
        }
        if (a & 0x0F) - (b16 & 0x0F) - c16 < 0 {
            psw |= 0x40;
        }
        if (((a & 0x7F) - (b16 & 0x7F) - c16) < 0) != (r < 0) {
            psw |= 0x04;
        }
        self.sfr[0xD0] = psw;
        self.sfr[0xE0] = (r & 0xFF) as u8;
    }

    #[inline]
    fn do_cjne(&mut self, a: u8, b: u8, rel: u8) {
        if a < b {
            self.sfr[0xD0] |= 0x80;
        } else {
            self.sfr[0xD0] &= 0x7F;
        }
        if a != b {
            self.branch_rel(rel);
        }
    }

    /// Advance Timer 0 and Timer 1 (modes 0/1/2) by `n` ticks.
    pub fn tick_timers(&mut self, n: u64) {
        let tcon = self.sfr[0x88];
        if (tcon & 0x10) != 0 {
            match self.sfr[0x89] & 3 {
                1 => {
                    let v = ((u64::from(self.sfr[0x8C]) << 8) | u64::from(self.sfr[0x8A])) + n;
                    if v > 0xFFFF {
                        self.sfr[0x88] |= 0x20;
                    }
                    let v16 = (v & 0xFFFF) as u16;
                    self.sfr[0x8C] = (v16 >> 8) as u8;
                    self.sfr[0x8A] = v16 as u8;
                }
                2 => {
                    let mut v = u64::from(self.sfr[0x8A]) + n;
                    if v > 0xFF {
                        v = u64::from(self.sfr[0x8C]) + (v - 0x100);
                        self.sfr[0x88] |= 0x20;
                    }
                    self.sfr[0x8A] = (v & 0xFF) as u8;
                }
                0 => {
                    let v =
                        ((u64::from(self.sfr[0x8C]) << 5) | u64::from(self.sfr[0x8A] & 0x1F)) + n;
                    if v > 0x1FFF {
                        self.sfr[0x88] |= 0x20;
                    }
                    let v13 = (v & 0x1FFF) as u16;
                    self.sfr[0x8C] = (v13 >> 5) as u8;
                    self.sfr[0x8A] = (self.sfr[0x8A] & 0xE0) | ((v13 & 0x1F) as u8);
                }
                _ => {}
            }
        }
        if (tcon & 0x40) != 0 {
            match (self.sfr[0x89] >> 4) & 3 {
                1 => {
                    let v = ((u64::from(self.sfr[0x8D]) << 8) | u64::from(self.sfr[0x8B])) + n;
                    if v > 0xFFFF {
                        self.sfr[0x88] |= 0x80;
                    }
                    let v16 = (v & 0xFFFF) as u16;
                    self.sfr[0x8D] = (v16 >> 8) as u8;
                    self.sfr[0x8B] = v16 as u8;
                }
                2 => {
                    let mut v = u64::from(self.sfr[0x8B]) + n;
                    if v > 0xFF {
                        v = u64::from(self.sfr[0x8D]) + (v - 0x100);
                        self.sfr[0x88] |= 0x80;
                    }
                    self.sfr[0x8B] = (v & 0xFF) as u8;
                }
                _ => {}
            }
        }
    }

    /// Check and vector any pending 8051 interrupt (INT0, T0, INT1, T1) respecting `IP` priority.
    pub fn check_irq(&mut self) {
        const IRQS: [(u8, u8, u16); 4] = [
            (0, 0x02, 0x0003),
            (1, 0x20, 0x000B),
            (2, 0x08, 0x0013),
            (3, 0x80, 0x001B),
        ];

        let ie = self.sfr[0xA8];
        if (ie & 0x80) == 0 {
            return;
        }
        let tcon = self.sfr[0x88];
        let ip = self.sfr[0xB8];
        let cur: i8 = self.insvc.last().map_or(-1, |&p| p as i8);

        for prio in [1i8, 0i8] {
            if prio <= cur {
                return;
            }
            for (n, flag, vec) in IRQS {
                if ((ie >> n) & 1) != 0 && (tcon & flag) != 0 && ((ip >> n) & 1) as i8 == prio {
                    // Edge flags and timer flags clear on vectoring; level INTx stay set by source.
                    if n == 1 || n == 3 || (tcon & if n == 0 { 1 } else { 4 }) != 0 {
                        self.sfr[0x88] = tcon & !flag;
                    }
                    let ret_pc = self.pc;
                    self.push_byte((ret_pc & 0xFF) as u8);
                    self.push_byte((ret_pc >> 8) as u8);
                    self.irq_log.push((self.icount, n, ret_pc));
                    self.pc = vec;
                    self.insvc.push(prio as u8);
                    return;
                }
            }
        }
    }

    /// Execute one 8051 instruction, update cycle/timer counters, and check pending IRQs.
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> Result<(), EmuError> {
        let pc = self.pc;
        self.cur_pc = pc;
        let op = self.read_code(pc);
        self.pc = pc.wrapping_add(1);

        match op {
            0x00 => {}
            // AJMP / ACALL (0x01, 0x11, 0x21, ..., 0xF1)
            0x01 | 0x11 | 0x21 | 0x31 | 0x41 | 0x51 | 0x61 | 0x71 | 0x81 | 0x91 | 0xA1 | 0xB1
            | 0xC1 | 0xD1 | 0xE1 | 0xF1 => {
                let hi = u16::from(op >> 5);
                let is_call = (op & 0x10) != 0;
                let lo = u16::from(self.imm());
                if is_call {
                    let ret = self.pc;
                    self.push_byte((ret & 0xFF) as u8);
                    self.push_byte((ret >> 8) as u8);
                }
                self.pc = (self.pc & 0xF800) | (hi << 8) | lo;
            }
            // LJMP
            0x02 => {
                let h = u16::from(self.read_code(self.pc));
                let l = u16::from(self.read_code(self.pc.wrapping_add(1)));
                self.pc = (h << 8) | l;
            }
            // LCALL
            0x12 => {
                let h = u16::from(self.read_code(self.pc));
                let l = u16::from(self.read_code(self.pc.wrapping_add(1)));
                let t = (h << 8) | l;
                let r = self.pc.wrapping_add(2);
                self.push_byte((r & 0xFF) as u8);
                self.push_byte((r >> 8) as u8);
                self.pc = t;
            }
            // RET
            0x22 => {
                let h = u16::from(self.pop_byte());
                let l = u16::from(self.pop_byte());
                self.pc = (h << 8) | l;
            }
            // RETI
            0x32 => {
                let h = u16::from(self.pop_byte());
                let l = u16::from(self.pop_byte());
                self.pc = (h << 8) | l;
                self.insvc.pop();
            }
            // RR / RRC / RL / RLC
            0x03 => {
                let a = self.sfr[0xE0];
                self.sfr[0xE0] = a.rotate_right(1);
            }
            0x13 => {
                let a = self.sfr[0xE0];
                let c = self.sfr[0xD0] >> 7;
                self.sfr[0xD0] = (self.sfr[0xD0] & 0x7F) | ((a & 1) << 7);
                self.sfr[0xE0] = (a >> 1) | (c << 7);
            }
            0x23 => {
                let a = self.sfr[0xE0];
                self.sfr[0xE0] = a.rotate_left(1);
            }
            0x33 => {
                let a = self.sfr[0xE0];
                let c = self.sfr[0xD0] >> 7;
                self.sfr[0xD0] = (self.sfr[0xD0] & 0x7F) | (a & 0x80);
                self.sfr[0xE0] = (a << 1) | c;
            }
            // INC A / DEC A
            0x04 => self.sfr[0xE0] = self.sfr[0xE0].wrapping_add(1),
            0x14 => self.sfr[0xE0] = self.sfr[0xE0].wrapping_sub(1),
            // INC / DEC direct, @Ri, Rn
            0x05 => {
                let a = self.imm();
                let v = if a >= 0x80 && is_std_sfr(a) {
                    self.sfr[usize::from(a)]
                } else {
                    self.rd(a, bus)
                };
                self.wd(a, v.wrapping_add(1), bus);
            }
            0x15 => {
                let a = self.imm();
                let v = if a >= 0x80 && is_std_sfr(a) {
                    self.sfr[usize::from(a)]
                } else {
                    self.rd(a, bus)
                };
                self.wd(a, v.wrapping_sub(1), bus);
            }
            0x06 | 0x07 => {
                let a = usize::from(self.ram[self.rn(op - 0x06)]);
                self.ram[a] = self.ram[a].wrapping_add(1);
            }
            0x16 | 0x17 => {
                let a = usize::from(self.ram[self.rn(op - 0x16)]);
                self.ram[a] = self.ram[a].wrapping_sub(1);
            }
            0x08..=0x0F => {
                let a = self.rn(op - 0x08);
                self.ram[a] = self.ram[a].wrapping_add(1);
            }
            0x18..=0x1F => {
                let a = self.rn(op - 0x18);
                self.ram[a] = self.ram[a].wrapping_sub(1);
            }
            // ADD / ADDC / SUBB
            0x24..=0x2F => {
                let v = self.get_mode(op - 0x20, bus);
                self.alu_add(v, 0);
            }
            0x34..=0x3F => {
                let v = self.get_mode(op - 0x30, bus);
                let c = self.sfr[0xD0] >> 7;
                self.alu_add(v, c);
            }
            0x94..=0x9F => {
                let v = self.get_mode(op - 0x90, bus);
                let c = self.sfr[0xD0] >> 7;
                self.alu_sub(v, c);
            }
            // ORL / ANL / XRL A, src
            0x44..=0x4F => {
                let v = self.get_mode(op - 0x40, bus);
                self.sfr[0xE0] |= v;
            }
            0x54..=0x5F => {
                let v = self.get_mode(op - 0x50, bus);
                self.sfr[0xE0] &= v;
            }
            0x64..=0x6F => {
                let v = self.get_mode(op - 0x60, bus);
                self.sfr[0xE0] ^= v;
            }
            // ORL / ANL / XRL dir, A / #imm
            0x42 | 0x43 | 0x52 | 0x53 | 0x62 | 0x63 => {
                let a = self.imm();
                let v = if (op & 1) != 0 {
                    self.imm()
                } else {
                    self.sfr[0xE0]
                };
                let o = if a < 0x80 {
                    self.ram[usize::from(a)]
                } else {
                    if a == 0xD0 {
                        self.parity();
                    }
                    self.sfr[usize::from(a)]
                };
                let r = match op & 0xF0 {
                    0x40 => o | v,
                    0x50 => o & v,
                    _ => o ^ v,
                };
                self.wd(a, r, bus);
            }
            // Bit branches: JBC / JB / JNB
            0x10 => {
                let b = self.imm();
                let r = self.imm();
                if self.rbit(b, bus) != 0 {
                    self.wbit(b, false, bus);
                    self.branch_rel(r);
                }
            }
            0x20 => {
                let b = self.imm();
                let r = self.imm();
                if self.rbit(b, bus) != 0 {
                    self.branch_rel(r);
                }
            }
            0x30 => {
                let b = self.imm();
                let r = self.imm();
                if self.rbit(b, bus) == 0 {
                    self.branch_rel(r);
                }
            }
            // JC / JNC / JZ / JNZ / SJMP
            0x40 => {
                let r = self.imm();
                if (self.sfr[0xD0] & 0x80) != 0 {
                    self.branch_rel(r);
                }
            }
            0x50 => {
                let r = self.imm();
                if (self.sfr[0xD0] & 0x80) == 0 {
                    self.branch_rel(r);
                }
            }
            0x60 => {
                let r = self.imm();
                if self.sfr[0xE0] == 0 {
                    self.branch_rel(r);
                }
            }
            0x70 => {
                let r = self.imm();
                if self.sfr[0xE0] != 0 {
                    self.branch_rel(r);
                }
            }
            0x80 => {
                let r = self.imm();
                self.branch_rel(r);
            }
            // Carry bit logic: ORL C, bit / ANL C, bit / ORL C, /bit / ANL C, /bit
            0x72 => {
                let b = self.imm();
                if self.rbit(b, bus) != 0 {
                    self.sfr[0xD0] |= 0x80;
                }
            }
            0x82 => {
                let b = self.imm();
                if self.rbit(b, bus) == 0 {
                    self.sfr[0xD0] &= 0x7F;
                }
            }
            0xA0 => {
                let b = self.imm();
                if self.rbit(b, bus) == 0 {
                    self.sfr[0xD0] |= 0x80;
                }
            }
            0xB0 => {
                let b = self.imm();
                if self.rbit(b, bus) != 0 {
                    self.sfr[0xD0] &= 0x7F;
                }
            }
            // JMP @A+DPTR
            0x73 => {
                let dptr = (u16::from(self.sfr[0x83]) << 8) | u16::from(self.sfr[0x82]);
                self.pc = dptr.wrapping_add(u16::from(self.sfr[0xE0]));
            }
            // MOV A/dir/@Ri/Rn, #imm
            0x74 => self.sfr[0xE0] = self.imm(),
            0x75 => {
                let a = self.imm();
                let v = self.imm();
                self.wd(a, v, bus);
            }
            0x76 | 0x77 => {
                let v = self.imm();
                let a = usize::from(self.ram[self.rn(op - 0x76)]);
                self.ram[a] = v;
            }
            0x78..=0x7F => {
                let v = self.imm();
                let a = self.rn(op - 0x78);
                self.ram[a] = v;
            }
            // MOVC A, @A+PC / @A+DPTR
            0x83 => {
                let ad = self.pc.wrapping_add(u16::from(self.sfr[0xE0]));
                bus.on_movc(self, ad);
                self.sfr[0xE0] = self.read_code(ad);
            }
            0x93 => {
                let dptr = (u16::from(self.sfr[0x83]) << 8) | u16::from(self.sfr[0x82]);
                let ad = dptr.wrapping_add(u16::from(self.sfr[0xE0]));
                bus.on_movc(self, ad);
                self.sfr[0xE0] = self.read_code(ad);
            }
            // DIV AB / MUL AB
            0x84 => {
                let a = self.sfr[0xE0];
                let b = self.sfr[0xF0];
                let mut psw = self.sfr[0xD0] & 0x7B;
                if let Some(q) = a.checked_div(b) {
                    self.sfr[0xE0] = q;
                    self.sfr[0xF0] = a % b;
                } else {
                    psw |= 0x04;
                }
                self.sfr[0xD0] = psw;
            }
            0xA4 => {
                let r = u16::from(self.sfr[0xE0]) * u16::from(self.sfr[0xF0]);
                let mut psw = self.sfr[0xD0] & 0x7B;
                if r > 0xFF {
                    psw |= 0x04;
                }
                self.sfr[0xD0] = psw;
                self.sfr[0xE0] = (r & 0xFF) as u8;
                self.sfr[0xF0] = (r >> 8) as u8;
            }
            // MOV dir, dir / MOV dir, @Ri / MOV dir, Rn
            0x85 => {
                let src = self.imm();
                let dst = self.imm();
                let v = self.rd(src, bus);
                self.wd(dst, v, bus);
            }
            0x86..=0x8F => {
                let v = self.get_mode(op - 0x80, bus);
                let dst = self.imm();
                self.wd(dst, v, bus);
            }
            // MOV DPTR, #imm16
            0x90 => {
                self.sfr[0x83] = self.imm();
                self.sfr[0x82] = self.imm();
            }
            // MOV bit, C / MOV C, bit
            0x92 => {
                let b = self.imm();
                let c = (self.sfr[0xD0] & 0x80) != 0;
                self.wbit(b, c, bus);
            }
            0xA2 => {
                let b = self.imm();
                if self.rbit(b, bus) != 0 {
                    self.sfr[0xD0] |= 0x80;
                } else {
                    self.sfr[0xD0] &= 0x7F;
                }
            }
            // INC DPTR
            0xA3 => {
                let v =
                    ((u16::from(self.sfr[0x83]) << 8) | u16::from(self.sfr[0x82])).wrapping_add(1);
                self.sfr[0x83] = (v >> 8) as u8;
                self.sfr[0x82] = v as u8;
            }
            // Undefined opcode 0xA5
            0xA5 => {
                return Err(EmuError::UndefinedOpcode { pc });
            }
            // MOV @Ri/Rn, dir
            0xA6 | 0xA7 => {
                let a = self.imm();
                let v = self.rd(a, bus);
                let dst = usize::from(self.ram[self.rn(op - 0xA6)]);
                self.ram[dst] = v;
            }
            0xA8..=0xAF => {
                let a = self.imm();
                let v = self.rd(a, bus);
                let dst = self.rn(op - 0xA8);
                self.ram[dst] = v;
            }
            // CPL / CLR / SETB bit & C
            0xB2 => {
                let b = self.imm();
                let cur = if b < 0x80 {
                    (self.ram[usize::from(0x20 + (b >> 3))] >> (b & 7)) & 1
                } else {
                    (self.sfr[usize::from(b & 0xF8)] >> (b & 7)) & 1
                };
                self.wbit(b, cur == 0, bus);
            }
            0xB3 => self.sfr[0xD0] ^= 0x80,
            0xC2 => {
                let b = self.imm();
                self.wbit(b, false, bus);
            }
            0xC3 => self.sfr[0xD0] &= 0x7F,
            0xD2 => {
                let b = self.imm();
                self.wbit(b, true, bus);
            }
            0xD3 => self.sfr[0xD0] |= 0x80,
            // CJNE
            0xB4 => {
                let v = self.imm();
                let r = self.imm();
                let a = self.sfr[0xE0];
                self.do_cjne(a, v, r);
            }
            0xB5 => {
                let da = self.imm();
                let v = self.rd(da, bus);
                let r = self.imm();
                let a = self.sfr[0xE0];
                self.do_cjne(a, v, r);
            }
            0xB6..=0xBF => {
                let a = self.get_mode(op - 0xB0, bus);
                let v = self.imm();
                let r = self.imm();
                self.do_cjne(a, v, r);
            }
            // PUSH / POP
            0xC0 => {
                let a = self.imm();
                let v = self.rd(a, bus);
                self.push_byte(v);
            }
            0xD0 => {
                let a = self.imm();
                let v = self.pop_byte();
                self.wd(a, v, bus);
            }
            // SWAP A
            0xC4 => {
                let a = self.sfr[0xE0];
                self.sfr[0xE0] = a.rotate_left(4);
            }
            // XCH
            0xC5 => {
                let a = self.imm();
                let v = self.rd(a, bus);
                let acc = self.sfr[0xE0];
                self.wd(a, acc, bus);
                self.sfr[0xE0] = v;
            }
            0xC6 | 0xC7 => {
                let a = usize::from(self.ram[self.rn(op - 0xC6)]);
                std::mem::swap(&mut self.ram[a], &mut self.sfr[0xE0]);
            }
            0xC8..=0xCF => {
                let a = self.rn(op - 0xC8);
                std::mem::swap(&mut self.ram[a], &mut self.sfr[0xE0]);
            }
            // DA A
            0xD4 => {
                let mut a = u16::from(self.sfr[0xE0]);
                let mut psw = self.sfr[0xD0];
                if (a & 0x0F) > 9 || (psw & 0x40) != 0 {
                    a += 6;
                }
                if a > 0xFF {
                    psw |= 0x80;
                }
                a &= 0x1FF;
                if ((a >> 4) & 0x1F) > 9 || (psw & 0x80) != 0 {
                    a += 0x60;
                }
                if a > 0xFF {
                    psw |= 0x80;
                }
                self.sfr[0xD0] = psw;
                self.sfr[0xE0] = (a & 0xFF) as u8;
            }
            // DJNZ dir, rel
            0xD5 => {
                let a = self.imm();
                let r = self.imm();
                let cur = if a < 0x80 {
                    self.ram[usize::from(a)]
                } else {
                    self.sfr[usize::from(a)]
                };
                let v = cur.wrapping_sub(1);
                self.wd(a, v, bus);
                if v != 0 {
                    self.branch_rel(r);
                }
            }
            // XCHD A, @Ri
            0xD6 | 0xD7 => {
                let a = usize::from(self.ram[self.rn(op - 0xD6)]);
                let v = self.ram[a];
                let acc = self.sfr[0xE0];
                self.ram[a] = (v & 0xF0) | (acc & 0x0F);
                self.sfr[0xE0] = (acc & 0xF0) | (v & 0x0F);
            }
            // DJNZ Rn, rel
            0xD8..=0xDF => {
                let r = self.imm();
                let a = self.rn(op - 0xD8);
                let v = self.ram[a].wrapping_sub(1);
                self.ram[a] = v;
                if v != 0 {
                    self.branch_rel(r);
                }
            }
            // MOVX A, @DPTR
            0xE0 => {
                let ad = (u16::from(self.sfr[0x83]) << 8) | u16::from(self.sfr[0x82]);
                let v = bus.xread(self, ad);
                self.sfr[0xE0] = v;
            }
            // MOVX A, @Ri / MOVX @Ri, A
            0xE2 | 0xE3 => {
                let ad = (u16::from(self.sfr[0xA0]) << 8) | u16::from(self.ram[self.rn(op - 0xE2)]);
                self.movx_ri += 1;
                let v = bus.xread(self, ad);
                self.sfr[0xE0] = v;
            }
            0xF2 | 0xF3 => {
                let ad = (u16::from(self.sfr[0xA0]) << 8) | u16::from(self.ram[self.rn(op - 0xF2)]);
                self.movx_ri += 1;
                let acc = self.sfr[0xE0];
                bus.xwrite(self, ad, acc);
            }
            // CLR A
            0xE4 => self.sfr[0xE0] = 0,
            // MOV A, dir / @Ri / Rn
            0xE5..=0xEF => {
                let v = self.get_mode(op - 0xE0, bus);
                self.sfr[0xE0] = v;
            }
            // MOVX @DPTR, A
            0xF0 => {
                let ad = (u16::from(self.sfr[0x83]) << 8) | u16::from(self.sfr[0x82]);
                let acc = self.sfr[0xE0];
                bus.xwrite(self, ad, acc);
            }
            // CPL A
            0xF4 => self.sfr[0xE0] ^= 0xFF,
            // MOV dir, A
            0xF5 => {
                let a = self.imm();
                let acc = self.sfr[0xE0];
                self.wd(a, acc, bus);
            }
            // MOV @Ri/Rn, A
            0xF6 | 0xF7 => {
                let a = usize::from(self.ram[self.rn(op - 0xF6)]);
                self.ram[a] = self.sfr[0xE0];
            }
            0xF8..=0xFF => {
                let a = self.rn(op - 0xF8);
                self.ram[a] = self.sfr[0xE0];
            }
        }

        let c = u64::from(OP_CYCLES[usize::from(op)]);
        self.cyc += c;
        self.icount += 1;
        if (self.sfr[0x88] & 0x50) != 0 {
            self.tick_timers(c * self.timer_div);
        }
        if (self.sfr[0xA8] & 0x80) != 0 && (self.sfr[0x88] & 0xAA) != 0 {
            self.check_irq();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alu_flags_daa_mul_div_and_xchd() {
        // Program:
        // MOV A,#0x7F; ADD A,#0x01 (OV=1, AC=1, C=0, A=0x80)
        // SUBB A,#0x01 (C=0, AC=1, OV=1, A=0x7F)
        // MOV A,#0x99; ADD A,#0x01; DA A (A=0x00, C=1)
        // MOV A,#0x14; MOV B,#0x10; MUL AB (A=0x40, B=0x01, OV=1, C=0)
        // MOV A,#0x25; MOV B,#0x07; DIV AB (A=0x05, B=0x02, OV=0, C=0)
        let prog: &[u8] = &[
            0x74, 0x7F, 0x24, 0x01, // ADD 0x7F+1 -> 0x80
            0x94, 0x01, // SUBB 0x80-1 -> 0x7F
            0x74, 0x99, 0x24, 0x01, 0xD4, // BCD 99 + 1 = 100 -> A=00, C=1
            0x74, 0x14, 0x75, 0xF0, 0x10, 0xA4, // MUL 20*16 = 320 (0x0140)
            0x74, 0x25, 0x75, 0xF0, 0x07, 0x84, // DIV 37/7 = 5 rem 2
        ];
        let mut cpu = C51::new(prog);
        let mut bus = PlainBus;

        cpu.step(&mut bus).unwrap();
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.sfr[0xE0], 0x80);
        assert_eq!(cpu.sfr[0xD0] & 0xC4, 0x44); // AC=1, OV=1, C=0

        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.sfr[0xE0], 0x7F);
        assert_eq!(cpu.sfr[0xD0] & 0xC4, 0x44); // AC=1, OV=1, C=0

        for _ in 0..3 {
            cpu.step(&mut bus).unwrap();
        }
        assert_eq!(cpu.sfr[0xE0], 0x00);
        assert_eq!(cpu.sfr[0xD0] & 0x80, 0x80); // C=1

        for _ in 0..3 {
            cpu.step(&mut bus).unwrap();
        }
        assert_eq!(cpu.sfr[0xE0], 0x40);
        assert_eq!(cpu.sfr[0xF0], 0x01);
        assert_eq!(cpu.sfr[0xD0] & 0x84, 0x04); // OV=1, C=0

        for _ in 0..3 {
            cpu.step(&mut bus).unwrap();
        }
        assert_eq!(cpu.sfr[0xE0], 0x05);
        assert_eq!(cpu.sfr[0xF0], 0x02);
        assert_eq!(cpu.sfr[0xD0] & 0x84, 0x00);
    }

    #[test]
    fn banking_sfr_ff_switches_upper_32k_and_records_writes() {
        let mut img = vec![0xFFu8; 0x18000];
        // C:0000: MOV 0xFF, #1; MOV DPTR, #0x8000; CLR A; MOVC A, @A+DPTR; MOV 0xFF, #0; CLR A; MOVC A, @A+DPTR
        let code: &[u8] = &[
            0x75, 0xFF, 0x01, 0x90, 0x80, 0x00, 0xE4, 0x93, 0x75, 0xFF, 0x00, 0xE4, 0x93,
        ];
        img[..code.len()].copy_from_slice(code);
        img[0x08000] = 0xB0; // Bank 0 at 0x8000
        img[0x10000] = 0xB1; // Bank 1 at 0x8000

        let mut cpu = C51::new(&img);
        let mut bus = PlainBus;
        assert!(cpu.is_banked());
        assert_eq!(cpu.bank_count(), 2);

        for _ in 0..4 {
            cpu.step(&mut bus).unwrap();
        }
        assert_eq!(cpu.bank, 1);
        assert_eq!(cpu.sfr[0xE0], 0xB1);
        assert_eq!(cpu.lin(0x8000), 0x10000);

        for _ in 0..3 {
            cpu.step(&mut bus).unwrap();
        }
        assert_eq!(cpu.bank, 0);
        assert_eq!(cpu.sfr[0xE0], 0xB0);
        assert_eq!(cpu.lin(0x8000), 0x08000);
        assert_eq!(cpu.bank_writes.get(&1), Some(&1));
        assert_eq!(cpu.bank_writes.get(&0), Some(&1));
    }

    #[test]
    fn timer0_overflow_vectors_irq_and_reti_pops_insvc() {
        let mut img = vec![0x00u8; 0x40];
        // 0x0000: MOV TMOD,#0x01; MOV TH0,#0xFF; MOV TL0,#0xFE; MOV IE,#0x82; SETB TR0; NOP; NOP
        let main: &[u8] = &[
            0x75, 0x89, 0x01, 0x75, 0x8C, 0xFF, 0x75, 0x8A, 0xFE, 0x75, 0xA8, 0x82, 0xD2, 0x8C,
            0x00, 0x00,
        ];
        img[0x20..0x20 + main.len()].copy_from_slice(main);
        // 0x0000: LJMP 0x0020
        img[0] = 0x02;
        img[1] = 0x00;
        img[2] = 0x20;
        // 0x000B (Timer 0 vector): INC R0; RETI
        img[0x0B] = 0x08;
        img[0x0C] = 0x32;

        let mut cpu = C51::new(&img);
        let mut bus = PlainBus;
        for _ in 0..12 {
            cpu.step(&mut bus).unwrap();
        }
        assert_eq!(cpu.ram[0], 1, "Timer 0 ISR must have incremented R0");
        assert_eq!(cpu.irq_log.len(), 1);
        assert_eq!(cpu.irq_log[0].1, 1);
        assert!(cpu.insvc.is_empty(), "RETI must pop insvc");
    }

    #[test]
    fn undefined_opcode_a5_returns_error() {
        let mut cpu = C51::new(&[0xA5]);
        let mut bus = PlainBus;
        assert!(matches!(
            cpu.step(&mut bus),
            Err(EmuError::UndefinedOpcode { pc: 0 })
        ));
    }
}
