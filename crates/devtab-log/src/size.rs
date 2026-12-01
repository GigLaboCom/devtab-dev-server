//! Sizes as `logging.toml` writes them: `4 MiB`, `512 KiB`, `1 GiB`, `300 B`, or a number of bytes.

const KIB: u64 = 1024;

/// Parses `4 MiB`, `4MiB`, `512 KiB`, `2 GiB`, `300 B` or `300`; the units are binary (`KiB` = 1024 bytes), and `K`,
/// `KB`, `M`, `MB`, `G`, `GB` are read the same.
pub fn parse(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let split = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    let (number, unit) = t.split_at(split);
    let number: u64 = number
        .parse()
        .map_err(|_| format!("`{text}` is not a size (such as \"4 MiB\")"))?;
    let factor = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => KIB,
        "m" | "mb" | "mib" => KIB * KIB,
        "g" | "gb" | "gib" => KIB * KIB * KIB,
        _ => return Err(format!("`{text}`: the unit is B, KiB, MiB or GiB")),
    };
    number
        .checked_mul(factor)
        .ok_or_else(|| format!("`{text}` is too large"))
}

/// A size as people read it: `512 B`, `3.1 KiB`, `64.0 MiB`.
#[allow(clippy::cast_precision_loss)] // shown with one decimal
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < KIB {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// A size as `logging.toml` writes it, exact: `4 MiB`, `2 KiB`, `1000 B`.
pub fn exact(bytes: u64) -> String {
    for (factor, unit) in [(KIB * KIB * KIB, "GiB"), (KIB * KIB, "MiB"), (KIB, "KiB")] {
        if bytes >= factor && bytes.is_multiple_of(factor) {
            return format!("{} {unit}", bytes / factor);
        }
    }
    format!("{bytes} B")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_read_in_binary_units() {
        assert_eq!(parse("4 MiB"), Ok(4 * 1024 * 1024));
        assert_eq!(parse("4MiB"), Ok(4 * 1024 * 1024));
        assert_eq!(parse(" 2 KiB "), Ok(2048));
        assert_eq!(parse("2kb"), Ok(2048));
        assert_eq!(parse("1 GiB"), Ok(1 << 30));
        assert_eq!(parse("300"), Ok(300));
        assert_eq!(parse("300 B"), Ok(300));
        assert!(parse("four MiB").is_err());
        assert!(parse("4 PiB").is_err());
        assert!(parse("1.5 MiB").is_err());
        assert!(parse("99999999999999999999 GiB").is_err());
    }

    #[test]
    fn sizes_are_written_for_people_and_for_the_file() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1536), "1.5 KiB");
        assert_eq!(human(64 * 1024 * 1024), "64.0 MiB");
        assert_eq!(exact(4 * 1024 * 1024), "4 MiB");
        assert_eq!(exact(2048), "2 KiB");
        assert_eq!(exact(1000), "1000 B");
    }
}
