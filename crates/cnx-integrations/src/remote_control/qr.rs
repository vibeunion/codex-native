//! Pure-Rust ISO/IEC 18004 QR Code Matrix Encoder (Byte Mode, ECC Level L, Versions 1..=8).
//!
//! Produces a boolean grid (`QrMatrix`) suitable for native GPUI `div()` grid rendering
//! and terminal/ASCII diagnostics with zero external crate dependencies.

use anyhow::{bail, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrMatrix {
    pub version: u8,
    pub size: usize,
    /// Row-major `size * size` grid (`true` = dark module, `false` = light module).
    pub modules: Vec<bool>,
}

impl QrMatrix {
    /// Encodes `payload` in ISO/IEC 18004 Byte mode at Error Correction Level L (Versions 1..=8,
    /// up to 192 bytes).
    pub fn encode(payload: &[u8]) -> Result<Self> {
        let spec = select_version_spec(payload.len())?;
        let data_codewords = build_data_codewords(payload, spec.total_data_codewords);
        let interleaved = build_and_interleave_ecc(&data_codewords, &spec);

        let size = (spec.version as usize) * 4 + 17;
        let mut base_grid = vec![false; size * size];
        let mut is_function = vec![false; size * size];

        draw_function_patterns(spec.version, size, &mut base_grid, &mut is_function);
        place_codewords(size, &interleaved, &mut base_grid, &is_function);

        let mut best_penalty = u32::MAX;
        let mut best_grid = base_grid.clone();

        for mask in 0..8u8 {
            let mut candidate = base_grid.clone();
            apply_data_mask(size, mask, &mut candidate, &is_function);
            draw_format_bits(size, mask, &mut candidate);
            let penalty = compute_mask_penalty(size, &candidate);
            if penalty < best_penalty {
                best_penalty = penalty;
                best_grid = candidate;
            }
        }

        Ok(Self {
            version: spec.version,
            size,
            modules: best_grid,
        })
    }

    #[inline]
    pub fn get(&self, row: usize, col: usize) -> bool {
        if row >= self.size || col >= self.size {
            return false;
        }
        self.modules[row * self.size + col]
    }

    /// Renders a compact half-block Unicode string (`▀`, `▄`, `█`, ` `) with a 2-module quiet zone.
    pub fn to_ascii_art(&self) -> String {
        let q = 2isize;
        let total = self.size as isize + q * 2;
        let sample = |r: isize, c: isize| -> bool {
            let mr = r - q;
            let mc = c - q;
            if mr < 0 || mc < 0 || mr >= self.size as isize || mc >= self.size as isize {
                false
            } else {
                self.get(mr as usize, mc as usize)
            }
        };
        let mut out = String::new();
        let mut r = 0isize;
        while r < total {
            for c in 0..total {
                let top = sample(r, c);
                let bot = if r + 1 < total {
                    sample(r + 1, c)
                } else {
                    false
                };
                out.push(match (top, bot) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                });
            }
            out.push('\n');
            r += 2;
        }
        out
    }
}

#[derive(Clone, Copy)]
struct VersionSpec {
    version: u8,
    total_data_codewords: usize,
    num_blocks: usize,
    ecc_per_block: usize,
    alignment_coords: &'static [usize],
}

const VERSION_SPECS_L: &[VersionSpec] = &[
    VersionSpec {
        version: 1,
        total_data_codewords: 19,
        num_blocks: 1,
        ecc_per_block: 7,
        alignment_coords: &[],
    },
    VersionSpec {
        version: 2,
        total_data_codewords: 34,
        num_blocks: 1,
        ecc_per_block: 10,
        alignment_coords: &[6, 18],
    },
    VersionSpec {
        version: 3,
        total_data_codewords: 55,
        num_blocks: 1,
        ecc_per_block: 15,
        alignment_coords: &[6, 22],
    },
    VersionSpec {
        version: 4,
        total_data_codewords: 80,
        num_blocks: 1,
        ecc_per_block: 20,
        alignment_coords: &[6, 26],
    },
    VersionSpec {
        version: 5,
        total_data_codewords: 108,
        num_blocks: 1,
        ecc_per_block: 26,
        alignment_coords: &[6, 30],
    },
    VersionSpec {
        version: 6,
        total_data_codewords: 136,
        num_blocks: 2,
        ecc_per_block: 18,
        alignment_coords: &[6, 34],
    },
    VersionSpec {
        version: 7,
        total_data_codewords: 156,
        num_blocks: 2,
        ecc_per_block: 20,
        alignment_coords: &[6, 22, 38],
    },
    VersionSpec {
        version: 8,
        total_data_codewords: 194,
        num_blocks: 2,
        ecc_per_block: 24,
        alignment_coords: &[6, 24, 42],
    },
];

fn select_version_spec(payload_len: usize) -> Result<VersionSpec> {
    for spec in VERSION_SPECS_L {
        let max_bytes = spec.total_data_codewords.saturating_sub(2);
        if payload_len <= max_bytes {
            return Ok(*spec);
        }
    }
    bail!("QR payload length ({payload_len} bytes) exceeds Version 8-L capacity (192 bytes)")
}

fn push_bits(buf: &mut Vec<bool>, val: u32, width: usize) {
    for shift in (0..width).rev() {
        buf.push(((val >> shift) & 1) != 0);
    }
}

fn build_data_codewords(payload: &[u8], total_codewords: usize) -> Vec<u8> {
    let capacity_bits = total_codewords * 8;
    let mut bits = Vec::with_capacity(capacity_bits);
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, payload.len() as u32, 8);
    for &b in payload {
        push_bits(&mut bits, u32::from(b), 8);
    }
    let term = (capacity_bits.saturating_sub(bits.len())).min(4);
    push_bits(&mut bits, 0, term);
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut out = Vec::with_capacity(total_codewords);
    for chunk in bits.as_chunks::<8>().0 {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | u8::from(bit);
        }
        out.push(byte);
    }
    let pads = [0xECu8, 0x11u8];
    let mut pad_idx = 0usize;
    while out.len() < total_codewords {
        out.push(pads[pad_idx % 2]);
        pad_idx += 1;
    }
    out
}

fn gf_mul(mut x: u8, mut y: u8) -> u8 {
    let mut z = 0u8;
    for _ in 0..8 {
        if (y & 1) != 0 {
            z ^= x;
        }
        let hi = (x & 0x80) != 0;
        x <<= 1;
        if hi {
            x ^= 0x1D;
        }
        y >>= 1;
    }
    z
}

fn rs_divisor(degree: usize) -> Vec<u8> {
    let mut result = vec![0u8; degree];
    result[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            result[j] = gf_mul(result[j], root);
            if j + 1 < degree {
                result[j] ^= result[j + 1];
            }
        }
        root = gf_mul(root, 0x02);
    }
    result
}

fn rs_remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; divisor.len()];
    for &b in data {
        let factor = b ^ rem[0];
        rem.remove(0);
        rem.push(0);
        for (r, &d) in rem.iter_mut().zip(divisor.iter()) {
            *r ^= gf_mul(d, factor);
        }
    }
    rem
}

fn build_and_interleave_ecc(data: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let block_len = spec.total_data_codewords / spec.num_blocks;
    let divisor = rs_divisor(spec.ecc_per_block);
    let mut data_blocks = Vec::with_capacity(spec.num_blocks);
    let mut ecc_blocks = Vec::with_capacity(spec.num_blocks);
    for b in 0..spec.num_blocks {
        let slice = &data[b * block_len..(b + 1) * block_len];
        data_blocks.push(slice);
        ecc_blocks.push(rs_remainder(slice, &divisor));
    }
    let mut out =
        Vec::with_capacity(spec.total_data_codewords + spec.num_blocks * spec.ecc_per_block);
    for i in 0..block_len {
        for blk in &data_blocks {
            out.push(blk[i]);
        }
    }
    for i in 0..spec.ecc_per_block {
        for ecc in &ecc_blocks {
            out.push(ecc[i]);
        }
    }
    out
}

fn set_func(
    size: usize,
    grid: &mut [bool],
    is_func: &mut [bool],
    row: isize,
    col: isize,
    dark: bool,
) {
    if row < 0 || col < 0 || row >= size as isize || col >= size as isize {
        return;
    }
    let idx = (row as usize) * size + (col as usize);
    grid[idx] = dark;
    is_func[idx] = true;
}

fn draw_finder(size: usize, grid: &mut [bool], is_func: &mut [bool], top: isize, left: isize) {
    for dr in -1..=7isize {
        for dc in -1..=7isize {
            let dark = if !(0..=6).contains(&dr) || !(0..=6).contains(&dc) {
                false
            } else {
                let edge = dr == 0 || dr == 6 || dc == 0 || dc == 6;
                let center = (2..=4).contains(&dr) && (2..=4).contains(&dc);
                edge || center
            };
            set_func(size, grid, is_func, top + dr, left + dc, dark);
        }
    }
}

fn draw_alignment(size: usize, grid: &mut [bool], is_func: &mut [bool], cr: isize, cc: isize) {
    for dr in -2..=2isize {
        for dc in -2..=2isize {
            let dist = dr.abs().max(dc.abs());
            set_func(size, grid, is_func, cr + dr, cc + dc, dist != 1);
        }
    }
}

fn draw_function_patterns(version: u8, size: usize, grid: &mut [bool], is_func: &mut [bool]) {
    for i in 0..size {
        let dark = i.is_multiple_of(2);
        set_func(size, grid, is_func, 6, i as isize, dark);
        set_func(size, grid, is_func, i as isize, 6, dark);
    }

    draw_finder(size, grid, is_func, 0, 0);
    draw_finder(size, grid, is_func, 0, size as isize - 7);
    draw_finder(size, grid, is_func, size as isize - 7, 0);

    let coords = VERSION_SPECS_L[(version - 1) as usize].alignment_coords;
    let n = coords.len();
    for (ri, &r) in coords.iter().enumerate() {
        for (ci, &c) in coords.iter().enumerate() {
            let overlaps_finder =
                (ri == 0 && ci == 0) || (ri == 0 && ci + 1 == n) || (ri + 1 == n && ci == 0);
            if !overlaps_finder {
                draw_alignment(size, grid, is_func, r as isize, c as isize);
            }
        }
    }

    for i in 0..9isize {
        if i != 6 {
            set_func(size, grid, is_func, 8, i, false);
            set_func(size, grid, is_func, i, 8, false);
        }
    }
    for i in 0..8isize {
        set_func(size, grid, is_func, 8, size as isize - 1 - i, false);
        set_func(size, grid, is_func, size as isize - 1 - i, 8, false);
    }
    set_func(size, grid, is_func, size as isize - 8, 8, true);

    if version >= 7 {
        let mut rem = u32::from(version);
        for _ in 0..12 {
            rem = (rem << 1) ^ (((rem >> 11) & 1) * 0x1F25);
        }
        let bits = (u32::from(version) << 12) | (rem & 0xFFF);
        for i in 0..18usize {
            let dark = ((bits >> i) & 1) != 0;
            let a = (size - 11 + (i % 3)) as isize;
            let b = (i / 3) as isize;
            set_func(size, grid, is_func, b, a, dark);
            set_func(size, grid, is_func, a, b, dark);
        }
    }
}

fn place_codewords(size: usize, codewords: &[u8], grid: &mut [bool], is_func: &[bool]) {
    let total_bits = codewords.len() * 8;
    let mut bit_idx = 0usize;
    let mut right = (size as isize) - 1;
    let mut upward = true;

    while right >= 1 {
        if right == 6 {
            right -= 1;
        }
        for step in 0..size {
            let row = if upward { size - 1 - step } else { step };
            for offset in 0..2isize {
                let col = (right - offset) as usize;
                let idx = row * size + col;
                if !is_func[idx] {
                    let dark = if bit_idx < total_bits {
                        let byte = codewords[bit_idx / 8];
                        ((byte >> (7 - (bit_idx % 8))) & 1) != 0
                    } else {
                        false
                    };
                    grid[idx] = dark;
                    bit_idx += 1;
                }
            }
        }
        upward = !upward;
        right -= 2;
    }
}

fn mask_bit(mask: u8, r: usize, c: usize) -> bool {
    match mask {
        0 => (r + c).is_multiple_of(2),
        1 => r.is_multiple_of(2),
        2 => c.is_multiple_of(3),
        3 => (r + c).is_multiple_of(3),
        4 => (r / 2 + c / 3).is_multiple_of(2),
        5 => (r * c) % 2 + (r * c) % 3 == 0,
        6 => ((r * c) % 2 + (r * c) % 3).is_multiple_of(2),
        _ => ((r + c) % 2 + (r * c) % 3).is_multiple_of(2),
    }
}

fn apply_data_mask(size: usize, mask: u8, grid: &mut [bool], is_func: &[bool]) {
    for r in 0..size {
        for c in 0..size {
            let idx = r * size + c;
            if !is_func[idx] && mask_bit(mask, r, c) {
                grid[idx] = !grid[idx];
            }
        }
    }
}

fn format_info_bits_level_l(mask: u8) -> u16 {
    let data = (0b01u16 << 3) | u16::from(mask & 0x07);
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ (((rem >> 9) & 1) * 0x537);
    }
    ((data << 10) | (rem & 0x3FF)) ^ 0x5412
}

fn draw_format_bits(size: usize, mask: u8, grid: &mut [bool]) {
    let bits = format_info_bits_level_l(mask);
    let bit = |i: usize| -> bool { ((bits >> i) & 1) != 0 };

    for i in 0..=5 {
        grid[i * size + 8] = bit(i);
    }
    grid[7 * size + 8] = bit(6);
    grid[8 * size + 8] = bit(7);
    grid[8 * size + 7] = bit(8);
    for i in 9..15 {
        grid[8 * size + (14 - i)] = bit(i);
    }

    for i in 0..8 {
        grid[8 * size + (size - 1 - i)] = bit(i);
    }
    for i in 8..15 {
        grid[(size - 15 + i) * size + 8] = bit(i);
    }
    grid[(size - 8) * size + 8] = true;
}

fn compute_mask_penalty(size: usize, grid: &[bool]) -> u32 {
    let mut penalty = 0u32;

    for r in 0..size {
        let mut run_color = grid[r * size];
        let mut run_len = 1u32;
        for c in 1..size {
            let cur = grid[r * size + c];
            if cur == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    penalty += 3 + (run_len - 5);
                }
                run_color = cur;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            penalty += 3 + (run_len - 5);
        }
    }
    for c in 0..size {
        let mut run_color = grid[c];
        let mut run_len = 1u32;
        for r in 1..size {
            let cur = grid[r * size + c];
            if cur == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    penalty += 3 + (run_len - 5);
                }
                run_color = cur;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            penalty += 3 + (run_len - 5);
        }
    }

    for r in 0..size - 1 {
        for c in 0..size - 1 {
            let v = grid[r * size + c];
            if grid[r * size + c + 1] == v
                && grid[(r + 1) * size + c] == v
                && grid[(r + 1) * size + c + 1] == v
            {
                penalty += 3;
            }
        }
    }

    let matches_finder_11 = |slice: &[bool]| -> bool {
        slice
            == [
                true, false, true, true, true, false, true, false, false, false, false,
            ]
            || slice
                == [
                    false, false, false, false, true, false, true, true, true, false, true,
                ]
    };
    if size >= 11 {
        for r in 0..size {
            let row = &grid[r * size..(r + 1) * size];
            for start in 0..=size - 11 {
                if matches_finder_11(&row[start..start + 11]) {
                    penalty += 40;
                }
            }
        }
        for c in 0..size {
            let col: Vec<bool> = (0..size).map(|r| grid[r * size + c]).collect();
            for start in 0..=size - 11 {
                if matches_finder_11(&col[start..start + 11]) {
                    penalty += 40;
                }
            }
        }
    }

    let dark_count = grid.iter().filter(|&&b| b).count() as i32;
    let total = (size * size) as i32;
    let k = ((dark_count * 20 - total * 10).abs() + total - 1) / total - 1;
    if k > 0 {
        penalty += (k as u32) * 10;
    }

    penalty
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_pairing_urls_with_valid_iso_18004_finders_and_format_bits() {
        assert_eq!(format_info_bits_level_l(0), 0x77C4);
        assert_eq!(format_info_bits_level_l(1), 0x72F3);

        let url = b"http://localhost:8788/#pair=AbCdEfGhIjKlMnOpQrStUvWx";
        let qr = QrMatrix::encode(url).unwrap();
        assert_eq!(qr.version, 3);
        assert_eq!(qr.size, 29);
        assert_eq!(qr.modules.len(), 29 * 29);

        for &(top, left) in &[(0usize, 0usize), (0, qr.size - 7), (qr.size - 7, 0)] {
            assert!(qr.get(top, left));
            assert!(qr.get(top + 6, left + 6));
            assert!(qr.get(top + 3, left + 3));
            assert!(!qr.get(top + 1, left + 1));
        }
        assert!(qr.get(qr.size - 8, 8));

        let ascii = qr.to_ascii_art();
        assert!(ascii.contains('█'));
        assert!(QrMatrix::encode(&vec![b'x'; 220]).is_err());
    }
}
