// SPDX-License-Identifier: GPL-2.0-only

//! SDCC `.map` symbol/area/function-range parsers and `.mem` stack parser.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::FwtoolError;

/// Parse SDCC `.map` symbol addresses (`^\s*(?:[CDXI]:\s+)?([0-9A-F]{8})\s+(\S+)`).
pub fn parse_map_symbols(map_text: &str) -> BTreeMap<String, u32> {
    let mut syms = BTreeMap::new();
    for line in map_text.lines() {
        let trimmed = line.trim_start();
        let rest = if let Some(after) = trimmed
            .strip_prefix("C:")
            .or_else(|| trimmed.strip_prefix("D:"))
            .or_else(|| trimmed.strip_prefix("X:"))
            .or_else(|| trimmed.strip_prefix("I:"))
        {
            if after.starts_with(char::is_whitespace) {
                after.trim_start()
            } else {
                continue;
            }
        } else {
            trimmed
        };

        let mut parts = rest.split_whitespace();
        let Some(hex_tok) = parts.next() else {
            continue;
        };
        let Some(name_tok) = parts.next() else {
            continue;
        };
        if hex_tok.len() == 8
            && hex_tok
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
            && let Ok(addr) = u32::from_str_radix(hex_tok, 16)
        {
            syms.insert(name_tok.to_string(), addr);
        }
    }
    syms
}

/// Read and parse an SDCC `.map` file into a symbol-to-address table.
pub fn parse_map_symbols_file(path: &Path) -> Result<BTreeMap<String, u32>, FwtoolError> {
    let text = fs::read_to_string(path).map_err(|source| FwtoolError::IoPath {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(parse_map_symbols(&text))
}

/// Parse SDCC `.map` area headers (`^([A-Z0-9_]+)\s+([0-9A-F]{8})\s+([0-9A-F]{8})\s+=`).
pub fn parse_map_areas(map_text: &str) -> BTreeMap<String, (u32, u32)> {
    let mut areas = BTreeMap::new();
    for line in map_text.lines() {
        if line.is_empty() || line.starts_with(char::is_whitespace) {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(name), Some(addr_s), Some(len_s), Some(eq)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if !eq.starts_with('=') {
            continue;
        }
        if !name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        {
            continue;
        }
        let is_hex8 = |s: &str| {
            s.len() == 8
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
        };
        if is_hex8(addr_s)
            && is_hex8(len_s)
            && let (Ok(addr), Ok(len)) = (
                u32::from_str_radix(addr_s, 16),
                u32::from_str_radix(len_s, 16),
            )
        {
            areas.insert(name.to_string(), (addr, len));
        }
    }
    areas
}

/// Parse `C:` code symbol `[start, end)` ranges from an SDCC `.map` file.
pub fn parse_code_fn_ranges(map_text: &str) -> BTreeMap<String, (u32, u32)> {
    let mut code_syms: Vec<(u32, String)> = Vec::new();
    for line in map_text.lines() {
        let trimmed = line.trim_start();
        let Some(after) = trimmed.strip_prefix("C:") else {
            continue;
        };
        if !after.starts_with(char::is_whitespace) {
            continue;
        }
        let mut parts = after.split_whitespace();
        let (Some(hex_tok), Some(name_tok)) = (parts.next(), parts.next()) else {
            continue;
        };
        if hex_tok.len() == 8
            && hex_tok
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
            && let Ok(addr) = u32::from_str_radix(hex_tok, 16)
        {
            code_syms.push((addr, name_tok.to_string()));
        }
    }
    code_syms.sort();
    let mut uniq: Vec<u32> = code_syms.iter().map(|(a, _)| *a).collect();
    uniq.dedup();
    let mut next_addr: BTreeMap<u32, u32> = BTreeMap::new();
    for pair in uniq.windows(2) {
        next_addr.insert(pair[0], pair[1]);
    }
    let mut out = BTreeMap::new();
    for (addr, name) in code_syms {
        let end = next_addr.get(&addr).copied().unwrap_or(addr + 0x200);
        out.insert(name, (addr, end));
    }
    out
}

/// Extract the available stack byte count from an SDCC `.mem` summary if present.
pub fn parse_mem_free_stack(mem_text: &str) -> Option<usize> {
    for line in mem_text.lines() {
        if let Some(after) = line.split("with ").nth(1)
            && let Some(num_str) = after.split(" bytes available").next()
            && line.contains("Stack starts at:")
            && let Ok(bytes) = num_str.trim().parse::<usize>()
        {
            return Some(bytes);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_symbols_areas_ranges_and_mem_stack() {
        let map = "\
HOME                               00000000    00003A12 =  14866. bytes (REL,CON,CODE)
BANK0                              00008000    00002000 =   8192. bytes (REL,CON,CODE)
      C:   00000100  _main
      C:   00000200  _hdmi_rx_read32
      D:   00000030  _tick_count
           00000050  __start__stack
";
        let syms = parse_map_symbols(map);
        assert_eq!(syms.get("_main"), Some(&0x0100));
        assert_eq!(syms.get("_tick_count"), Some(&0x0030));
        assert_eq!(syms.get("__start__stack"), Some(&0x0050));

        let areas = parse_map_areas(map);
        assert_eq!(areas.get("HOME"), Some(&(0x0000, 0x3A12)));
        assert_eq!(areas.get("BANK0"), Some(&(0x8000, 0x2000)));

        let ranges = parse_code_fn_ranges(map);
        assert_eq!(ranges.get("_main"), Some(&(0x0100, 0x0200)));
        assert_eq!(ranges.get("_hdmi_rx_read32"), Some(&(0x0200, 0x0400)));

        let mem = "Stack starts at: 0x50 (sp set to 0x4f) with 176 bytes available.\n";
        assert_eq!(parse_mem_free_stack(mem), Some(176));
    }
}
