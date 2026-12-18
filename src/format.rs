#![forbid(unsafe_code)]

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitMode {
    Bytes,
    Bits,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct StackStr<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackStr<N> {
    pub const fn empty() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    pub fn as_str(&self) -> &str {
        // SAFETY-FREE: only valid ASCII/UTF-8 bytes are pushed into `buf`.
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) {
        let avail = N.saturating_sub(self.len);
        let count = avail.min(bytes.len());
        self.buf[self.len..self.len + count].copy_from_slice(&bytes[..count]);
        self.len += count;
    }

    pub fn push_byte(&mut self, b: u8) {
        if self.len < N {
            self.buf[self.len] = b;
            self.len += 1;
        }
    }

    #[allow(dead_code)]
    pub fn write_utf16(self, out: &mut [u16]) -> usize {
        let mut i = 0;
        for ch in self.as_str().encode_utf16() {
            if i + 1 >= out.len() {
                break;
            }
            out[i] = ch;
            i += 1;
        }
        if !out.is_empty() {
            out[i] = 0;
        }
        i
    }
}

impl<const N: usize> fmt::Debug for StackStr<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl<const N: usize> fmt::Display for StackStr<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

fn push_u64<const N: usize>(out: &mut StackStr<N>, mut n: u64) {
    let mut tmp = [0u8; 20];
    let mut idx = tmp.len();
    if n == 0 {
        out.push_byte(b'0');
        return;
    }
    while n > 0 {
        idx -= 1;
        tmp[idx] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    out.push_bytes(&tmp[idx..]);
}

fn push_scaled_decimal<const N: usize>(out: &mut StackStr<N>, value: f64, decimals: u8) {
    match decimals {
        2 => {
            let scaled = (value * 100.0).round() as u64;
            let whole = scaled / 100;
            let frac = scaled % 100;
            push_u64(out, whole);
            out.push_byte(b'.');
            out.push_byte(b'0' + (frac / 10) as u8);
            out.push_byte(b'0' + (frac % 10) as u8);
        }
        1 => {
            let scaled = (value * 10.0).round() as u64;
            let whole = scaled / 10;
            let frac = scaled % 10;
            push_u64(out, whole);
            out.push_byte(b'.');
            out.push_byte(b'0' + frac as u8);
        }
        _ => {
            let whole = value.round() as u64;
            push_u64(out, whole);
        }
    }
}

fn format_scaled_value(mut val: f64, step: f64, units: &[&[u8]; 4]) -> StackStr<32> {
    if !val.is_finite() || val < 0.0 {
        val = 0.0;
    }

    let mut unit_idx = 0usize;
    while val >= 1000.0 && unit_idx + 1 < units.len() {
        val /= step;
        unit_idx += 1;
    }

    // Check if rounding at 0 decimals pushes 999.6..999.99 into 1000 and should promote unit.
    if val >= 999.5 && unit_idx + 1 < units.len() {
        val /= step;
        unit_idx += 1;
    }

    let decimals = if val < 10.0 {
        if (val * 100.0).round() >= 1000.0 {
            1
        } else {
            2
        }
    } else if val < 100.0 {
        u8::from((val * 10.0).round() < 1000.0)
    } else {
        0
    };

    let mut out = StackStr::<32>::empty();
    push_scaled_decimal(&mut out, val, decimals);
    out.push_byte(b' ');
    out.push_bytes(units[unit_idx]);
    out
}

pub fn format_speed(bytes_per_sec: f64, mode: UnitMode) -> StackStr<32> {
    const BYTE_UNITS: [&[u8]; 4] = [b"B/s", b"KB/s", b"MB/s", b"GB/s"];
    const BIT_UNITS: [&[u8]; 4] = [b"bps", b"Kbps", b"Mbps", b"Gbps"];

    match mode {
        UnitMode::Bytes => format_scaled_value(bytes_per_sec, 1024.0, &BYTE_UNITS),
        UnitMode::Bits => format_scaled_value(bytes_per_sec * 8.0, 1000.0, &BIT_UNITS),
    }
}

pub fn format_arrow_speed(arrow: &str, bytes_per_sec: f64, mode: UnitMode) -> StackStr<32> {
    let mut out = StackStr::<32>::empty();
    out.push_bytes(arrow.as_bytes());
    out.push_byte(b' ');
    let val = format_speed(bytes_per_sec, mode);
    out.push_bytes(val.as_str().as_bytes());
    out
}

pub fn format_total_bytes(bytes: u64) -> StackStr<32> {
    const TOTAL_UNITS: [&[u8]; 4] = [b"B", b"KB", b"MB", b"GB"];
    format_scaled_value(bytes as f64, 1024.0, &TOTAL_UNITS)
}

/// Formats session elapsed time compactly as `42s`, `12m04s`, or `1h02m`.
pub fn format_elapsed_secs(secs: f64) -> StackStr<16> {
    let mut out = StackStr::<16>::empty();
    let total = if secs.is_finite() && secs > 0.0 {
        secs as u64
    } else {
        0
    };
    if total >= 3600 {
        push_u64(&mut out, total / 3600);
        out.push_byte(b'h');
        let mins = (total % 3600) / 60;
        if mins < 10 {
            out.push_byte(b'0');
        }
        push_u64(&mut out, mins);
        out.push_byte(b'm');
    } else if total >= 60 {
        push_u64(&mut out, total / 60);
        out.push_byte(b'm');
        let secs_left = total % 60;
        if secs_left < 10 {
            out.push_byte(b'0');
        }
        push_u64(&mut out, secs_left);
        out.push_byte(b's');
    } else {
        push_u64(&mut out, total);
        out.push_byte(b's');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_promotion_works() {
        assert_eq!(format_speed(9.996, UnitMode::Bytes).as_str(), "10.0 B/s");
        assert_eq!(format_speed(99.96, UnitMode::Bytes).as_str(), "100 B/s");
        assert_eq!(format_speed(999.6, UnitMode::Bytes).as_str(), "0.98 KB/s");
    }

    #[test]
    fn utf16_conversion_works() {
        let s = format_speed(1024.0, UnitMode::Bytes);
        let mut wide = [0u16; 16];
        let len = s.write_utf16(&mut wide);
        assert_eq!(String::from_utf16_lossy(&wide[..len]), "1.00 KB/s");
        assert_eq!(wide[len], 0);
    }

    #[test]
    fn arrow_speed_formats_into_stack_buffer() {
        assert_eq!(
            format_arrow_speed("↑", 12.4 * 1024.0 * 1024.0, UnitMode::Bytes).as_str(),
            "↑ 12.4 MB/s"
        );
        assert_eq!(
            format_arrow_speed("↓", 148.0 * 1024.0 * 1024.0, UnitMode::Bytes).as_str(),
            "↓ 148 MB/s"
        );
        assert_eq!(format_total_bytes(0).as_str(), "0.00 B");
        assert_eq!(format_total_bytes(1_048_576).as_str(), "1.00 MB");
    }

    #[test]
    fn bytes_mode_boundaries() {
        assert_eq!(format_speed(0.0, UnitMode::Bytes).as_str(), "0.00 B/s");
        assert_eq!(format_speed(1.0, UnitMode::Bytes).as_str(), "1.00 B/s");
        assert_eq!(format_speed(9.99, UnitMode::Bytes).as_str(), "9.99 B/s");
        assert_eq!(format_speed(10.0, UnitMode::Bytes).as_str(), "10.0 B/s");
        assert_eq!(format_speed(99.9, UnitMode::Bytes).as_str(), "99.9 B/s");
        assert_eq!(format_speed(100.0, UnitMode::Bytes).as_str(), "100 B/s");
        assert_eq!(format_speed(999.0, UnitMode::Bytes).as_str(), "999 B/s");
        assert_eq!(format_speed(1000.0, UnitMode::Bytes).as_str(), "0.98 KB/s");
        assert_eq!(format_speed(1023.0, UnitMode::Bytes).as_str(), "1.00 KB/s");
        assert_eq!(format_speed(1024.0, UnitMode::Bytes).as_str(), "1.00 KB/s");
        assert_eq!(
            format_speed(1_048_575.0, UnitMode::Bytes).as_str(),
            "1.00 MB/s"
        );
        assert_eq!(
            format_speed(1_048_576.0, UnitMode::Bytes).as_str(),
            "1.00 MB/s"
        );
        assert_eq!(
            format_speed(10.0 * 1024.0 * 1024.0, UnitMode::Bytes).as_str(),
            "10.0 MB/s"
        );
        assert_eq!(
            format_speed(1_073_741_824.0, UnitMode::Bytes).as_str(),
            "1.00 GB/s"
        );
        assert_eq!(
            format_speed(500.0 * 1024.0 * 1024.0 * 1024.0, UnitMode::Bytes).as_str(),
            "500 GB/s"
        );
    }

    #[test]
    fn bits_mode_boundaries() {
        assert_eq!(format_speed(0.0, UnitMode::Bits).as_str(), "0.00 bps");
        assert_eq!(format_speed(1.0, UnitMode::Bits).as_str(), "8.00 bps");
        assert_eq!(format_speed(124.0, UnitMode::Bits).as_str(), "992 bps");
        assert_eq!(format_speed(125.0, UnitMode::Bits).as_str(), "1.00 Kbps");
        assert_eq!(
            format_speed(125_000.0, UnitMode::Bits).as_str(),
            "1.00 Mbps"
        );
        assert_eq!(
            format_speed(125_000_000.0, UnitMode::Bits).as_str(),
            "1.00 Gbps"
        );
    }

    #[test]
    fn invalid_inputs_clamp_safely() {
        assert_eq!(format_speed(-50.0, UnitMode::Bytes).as_str(), "0.00 B/s");
        assert_eq!(format_speed(f64::NAN, UnitMode::Bytes).as_str(), "0.00 B/s");
        assert_eq!(
            format_speed(f64::INFINITY, UnitMode::Bytes).as_str(),
            "0.00 B/s"
        );
    }
}
