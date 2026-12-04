// SPDX-License-Identifier: GPL-2.0-only

//! Intel HEX reader (banked V3 `HOME`/`BANK0`/`BANK1` -> 96 KiB `.code`) and flat writer.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use ms213x_proto::cfg::V3_BANK0_MIRROR_DST;
use ms213x_proto::image::V3_BANKED_CODE_LEN;

use crate::FwtoolError;

fn parse_hex_bytes(hex: &str, line: usize) -> Result<Vec<u8>, FwtoolError> {
    if !hex.len().is_multiple_of(2) {
        return Err(FwtoolError::Ihex {
            line,
            msg: "odd hex digit count".into(),
        });
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    for pair in bytes.as_chunks::<2>().0 {
        let s = std::str::from_utf8(pair).map_err(|_| FwtoolError::Ihex {
            line,
            msg: "non-ASCII hex byte".into(),
        })?;
        let val = u8::from_str_radix(s, 16).map_err(|_| FwtoolError::Ihex {
            line,
            msg: format!("invalid hex byte '{s}'"),
        })?;
        out.push(val);
    }
    Ok(out)
}

/// Parse a banked SDCC Intel HEX image (`HOME 0x00000..0x07FFF`, `BANK0 0x08000..0x0FFCF`,
/// `BANK1 0x18000..0x1FFFF`) into a 96 KiB (`0x18000` B) `0xFF`-filled code buffer.
pub fn parse_ihx_banked(ihx_text: &str) -> Result<Vec<u8>, FwtoolError> {
    let mut code = vec![0xFFu8; V3_BANKED_CODE_LEN];
    let mut upper: usize = 0;

    for (idx, raw) in ihx_text.lines().enumerate() {
        let lineno = idx + 1;
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Some(hex) = line.strip_prefix(':') else {
            return Err(FwtoolError::Ihex {
                line: lineno,
                msg: "missing ':'".into(),
            });
        };
        let rec = parse_hex_bytes(hex, lineno)?;
        if rec.len() < 5 {
            return Err(FwtoolError::Ihex {
                line: lineno,
                msg: "record too short".into(),
            });
        }
        let sum: u8 = rec.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        if sum != 0 {
            return Err(FwtoolError::Ihex {
                line: lineno,
                msg: "bad checksum".into(),
            });
        }
        let n = usize::from(rec[0]);
        if rec.len() != n + 5 {
            return Err(FwtoolError::Ihex {
                line: lineno,
                msg: format!("length byte {n} disagrees with record size {}", rec.len()),
            });
        }
        let addr16 = usize::from(u16::from_be_bytes([rec[1], rec[2]]));
        let rtype = rec[3];
        let data = &rec[4..4 + n];

        match rtype {
            0x00 => {
                for (i, &b) in data.iter().enumerate() {
                    let a24 = upper + addr16 + i;
                    let phys = if a24 < 0x08000 {
                        a24
                    } else if (0x08000..0x10000).contains(&a24) {
                        if a24 >= V3_BANK0_MIRROR_DST {
                            return Err(FwtoolError::Ihex {
                                line: lineno,
                                msg: format!(
                                    "BANK0 code at 0x{a24:05X} intrudes into reserved B0:FFD0..FFFF"
                                ),
                            });
                        }
                        a24
                    } else if (0x18000..0x20000).contains(&a24) {
                        0x10000 + (a24 - 0x18000)
                    } else {
                        return Err(FwtoolError::Ihex {
                            line: lineno,
                            msg: format!("IHX byte at unmapped 24-bit address 0x{a24:06X}"),
                        });
                    };
                    code[phys] = b;
                }
            }
            0x01 => break,
            0x04 => {
                if n != 2 {
                    return Err(FwtoolError::Ihex {
                        line: lineno,
                        msg: format!("bad ELA length {n}"),
                    });
                }
                upper = usize::from(u16::from_be_bytes([data[0], data[1]])) << 16;
            }
            0x02 => {
                if n != 2 {
                    return Err(FwtoolError::Ihex {
                        line: lineno,
                        msg: format!("bad ESA length {n}"),
                    });
                }
                upper = usize::from(u16::from_be_bytes([data[0], data[1]])) << 4;
            }
            other => {
                return Err(FwtoolError::Ihex {
                    line: lineno,
                    msg: format!("unsupported record type 0x{other:02X}"),
                });
            }
        }
    }

    Ok(code)
}

/// Format a flat `<= 64 KiB` binary slice as standard 16-byte-per-record Intel HEX.
pub fn write_ihex(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() / 16 + 2) * 45);
    for (chunk_idx, chunk) in data.chunks(16).enumerate() {
        let addr = (chunk_idx * 16) as u16;
        let mut sum: u8 = (chunk.len() as u8)
            .wrapping_add((addr >> 8) as u8)
            .wrapping_add(addr as u8);
        let _ = write!(&mut out, ":{:02X}{:04X}00", chunk.len(), addr);
        for &b in chunk {
            sum = sum.wrapping_add(b);
            let _ = write!(&mut out, "{b:02X}");
        }
        let csum = 0u8.wrapping_sub(sum);
        let _ = writeln!(&mut out, "{csum:02X}");
    }
    out.push_str(":00000001FF\n");
    out
}

/// Write a flat binary slice as Intel HEX to `path`.
pub fn write_ihex_file(data: &[u8], path: &Path) -> Result<(), FwtoolError> {
    let text = write_ihex(data);
    fs::write(path, text).map_err(|source| FwtoolError::IoPath {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_flat_ihex_and_parses_banked_ela() {
        let ihx = "\
:020000001234B8
:020000040001F9
:028000005678B0
:00000001FF
";
        let code = parse_ihx_banked(ihx).unwrap();
        assert_eq!(code.len(), V3_BANKED_CODE_LEN);
        assert_eq!(&code[0..2], &[0x12, 0x34]);
        assert_eq!(&code[0x10000..0x10002], &[0x56, 0x78]);
        assert_eq!(code[0x08000], 0xFF);

        let flat_hex = write_ihex(&[0x02, 0x00, 0x30]);
        assert_eq!(flat_hex, ":03000000020030CB\n:00000001FF\n");
    }
}
