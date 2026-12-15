//! A NumPy `.npy` array read, as much of the format as the pack's
//! spectral table uses: little-endian floats, C order, any shape. The
//! file is untrusted, so the header is parsed strictly and every
//! length is checked before it is used.

/// An array's shape and values, widened to f32.
#[derive(Debug, Clone, PartialEq)]
pub struct Array {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

/// The longest header we read; NumPy pads its own to 64 or 128 bytes.
const MAX_HEADER: usize = 64 * 1024;

/// An array from a `.npy` file's bytes, of at most `max_values` values.
pub fn parse(bytes: &[u8], max_values: usize) -> Result<Array, String> {
    let rest = bytes
        .strip_prefix(b"\x93NUMPY")
        .ok_or("not a .npy file: no magic")?;
    let (&major, rest) = rest.split_first().ok_or("truncated")?;
    let (_minor, rest) = rest.split_first().ok_or("truncated")?;
    let (len, rest) = match major {
        1 => {
            let (l, r) = rest.split_at_checked(2).ok_or("truncated")?;
            (u16::from_le_bytes([l[0], l[1]]) as usize, r)
        }
        2 | 3 => {
            let (l, r) = rest.split_at_checked(4).ok_or("truncated")?;
            (u32::from_le_bytes([l[0], l[1], l[2], l[3]]) as usize, r)
        }
        v => return Err(format!("format version {v}, 1 to 3 known")),
    };
    if len > MAX_HEADER {
        return Err(format!("a header of {len} bytes"));
    }
    let (header, data) = rest.split_at_checked(len).ok_or("truncated header")?;
    let header = std::str::from_utf8(header).map_err(|_| "the header is not text")?;
    let descr = value(header, "descr")?;
    let order = value(header, "fortran_order")?;
    let shape = value(header, "shape")?;
    let width = match descr {
        "'<f2'" => 2,
        "'<f4'" => 4,
        "'<f8'" => 8,
        d => return Err(format!("element type {d}, little-endian floats wanted")),
    };
    if order != "False" {
        return Err("Fortran order".into());
    }
    let shape = parse_shape(shape)?;
    let count = shape
        .iter()
        .try_fold(1usize, |a, &d| a.checked_mul(d))
        .filter(|&c| c <= max_values)
        .ok_or_else(|| format!("shape {shape:?} is over {max_values} values"))?;
    let want = count
        .checked_mul(width)
        .ok_or_else(|| format!("shape {shape:?} is too large"))?;
    if data.len() != want {
        return Err(format!(
            "{} bytes of data for shape {shape:?}, {want} wanted",
            data.len()
        ));
    }
    let data = match width {
        2 => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| half::f16::from_le_bytes(*b).to_f32())
            .collect(),
        4 => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect(),
        _ => data
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| f64::from_le_bytes(*b) as f32)
            .collect(),
    };
    Ok(Array { shape, data })
}

/// A key's value in the header's Python dict literal, as written:
/// up to the next top-level comma or the closing brace.
fn value<'a>(header: &'a str, key: &str) -> Result<&'a str, String> {
    let quoted = format!("'{key}':");
    let start = header
        .find(&quoted)
        .ok_or_else(|| format!("no {key} in the header"))?
        + quoted.len();
    let tail = &header[start..];
    let mut depth = 0usize;
    for (i, c) in tail.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1).ok_or("unbalanced header")?,
            ',' | '}' if depth == 0 => return Ok(tail[..i].trim()),
            _ => {}
        }
    }
    Err(format!("{key} runs off the header"))
}

/// `(192, 192, 81)`, `(5,)`, or `()`.
fn parse_shape(s: &str) -> Result<Vec<usize>, String> {
    let inner = s
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .ok_or_else(|| format!("shape {s}"))?;
    let dims: Vec<usize> = inner
        .split(',')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| d.parse().map_err(|_| format!("shape {s}")))
        .collect::<Result<_, _>>()?;
    if dims.len() > 8 {
        return Err(format!("shape {s}"));
    }
    Ok(dims)
}

/// An array of half floats in the format, for the made pack
/// ([`crate::testing`]) and the tests.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn write_f16(shape: &[usize], values: &[f32]) -> Vec<u8> {
    let dims: Vec<String> = shape.iter().map(|d| d.to_string()).collect();
    let dims = if dims.len() == 1 {
        format!("({},)", dims[0])
    } else {
        format!("({})", dims.join(", "))
    };
    let mut header = format!("{{'descr': '<f2', 'fortran_order': False, 'shape': {dims}, }}");
    while (10 + header.len() + 1) % 64 != 0 {
        header.push(' ');
    }
    header.push('\n');
    let mut out = b"\x93NUMPY\x01\x00".to_vec();
    out.extend_from_slice(&(header.len() as u16).to_le_bytes());
    out.extend_from_slice(header.as_bytes());
    for v in values {
        out.extend_from_slice(&half::f16::from_f32(*v).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_numpy_writes() {
        let values: Vec<f32> = (0..24).map(|i| i as f32 * 0.25).collect();
        let bytes = write_f16(&[2, 3, 4], &values);
        let a = parse(&bytes, 1000).unwrap();
        assert_eq!(a.shape, vec![2, 3, 4]);
        assert_eq!(a.data, values);
    }

    #[test]
    fn refuses_what_does_not_add_up() {
        let values = [1.0f32; 6];
        let good = write_f16(&[2, 3], &values);
        // Short data, long data, every truncation, and a cap.
        assert!(parse(&good[..good.len() - 1], 1000).is_err());
        let mut long = good.clone();
        long.extend_from_slice(&[0, 0]);
        assert!(parse(&long, 1000).is_err());
        for cut in 0..good.len() - 1 {
            assert!(parse(&good[..cut], 1000).is_err(), "cut at {cut}");
        }
        assert!(parse(&good, 5).is_err());
        // Another element type, Fortran order, and a shape whose count
        // overflows.
        let swap = |from: &str, to: &str| {
            let s = String::from_utf8_lossy(&good).replace(from, to);
            s.into_bytes()
        };
        assert!(parse(&swap("'<f2'", "'>f2'"), 1000).is_err());
        assert!(parse(&swap("False", "True "), 1000).is_err());
        let huge = "{'descr': '<f2', 'fortran_order': False, 'shape': (4294967296, 4294967296, 4294967296), }\n";
        let mut overflow = b"\x93NUMPY\x01\x00".to_vec();
        overflow.extend_from_slice(&(huge.len() as u16).to_le_bytes());
        overflow.extend_from_slice(huge.as_bytes());
        assert!(parse(&overflow, usize::MAX).is_err());
        // A count that fits, whose byte length does not: 2^62 values of
        // two bytes, under no cap.
        let wide = "{'descr': '<f2', 'fortran_order': False, 'shape': (4611686018427387904,), }\n";
        let mut wide_bytes = b"\x93NUMPY\x01\x00".to_vec();
        wide_bytes.extend_from_slice(&(wide.len() as u16).to_le_bytes());
        wide_bytes.extend_from_slice(wide.as_bytes());
        assert!(parse(&wide_bytes, usize::MAX).is_err());
        assert!(parse(b"not numpy at all", 1000).is_err());
    }
}
