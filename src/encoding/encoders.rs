//! Encoding values into BinaryCIF encoding chains: the inverse of the decoders.
//!
//! Each function picks an encoding chain for its column automatically, choosing the
//! smallest of several candidates, much like the Mol* encoder does. Encoding is
//! lossless: decoding the result gives back exactly the values that went in.
//!
//! - Integers: `ByteArray`, optionally preceded by `Delta`, `RunLength`, or both, with
//!   `IntegerPacking` when it makes the data smaller.
//! - Floats: `FixedPoint` with the fewest decimal digits that reproduce every value
//!   exactly, then the integer chain. Columns where that doesn't work, or isn't
//!   smaller, are stored as raw `Float64`.
//! - Strings: `StringArray`, storing each distinct string once, with the indices and
//!   offsets encoded as integers.
//! - Masks: omitted when every value is present, otherwise encoded as integers.
//!
//! "Exactly" means what a reader that divides by the `FixedPoint` factor gets, as this
//! crate, biotite, and python-mmcif do. Mol* multiplies by `1 / factor` instead, so it
//! can read a value one bit off (`18.150000000000002` for `18.15`), just as it does for
//! the `FixedPoint` columns in files PDBe writes with Mol*.

use crate::encoding::{DataType, EncodedData, Encoding};
use serde_bytes::ByteBuf;
use std::collections::HashMap;

const INT32_RANGE: std::ops::RangeInclusive<i64> = i32::MIN as i64..=i32::MAX as i64;

/// Most decimal digits tried for `FixedPoint`.
const MAX_FIXED_POINT_DIGITS: i32 = 9;

/// Encode an integer column.
///
/// Values must fit in BinaryCIF's integer types: all within `i32`, or all within
/// `u32` (non-negative).
pub fn encode_int(values: &[i64]) -> anyhow::Result<EncodedData> {
    if let Some(&v) = values.iter().find(|v| !INT32_RANGE.contains(v)) {
        anyhow::ensure!(
            values.iter().all(|&v| (0..=u32::MAX as i64).contains(&v)),
            "integer {v} cannot be stored in BinaryCIF: a column must fit in int32 or uint32"
        );
        // Too large for the int32 transforms: store as raw uint32.
        let data = values
            .iter()
            .flat_map(|&v| (v as u32).to_le_bytes())
            .collect();
        return Ok(raw(DataType::Uint32, data));
    }

    let n = values.len();
    let src_size = i32::try_from(n).map_err(|_| anyhow::anyhow!("column has too many rows"))?;
    let mut best = pack(values, Vec::new());
    let mut consider = |candidate: EncodedData| {
        if candidate.data.len() < best.data.len() {
            best = candidate;
        }
    };
    let deltas = delta(values);
    if let Some((origin, d)) = &deltas {
        consider(pack(d, vec![delta_step(*origin)]));
    }
    consider(pack(&run_length(values), vec![run_length_step(src_size)]));
    if let Some((origin, d)) = &deltas {
        consider(pack(
            &run_length(d),
            vec![delta_step(*origin), run_length_step(src_size)],
        ));
    }
    Ok(best)
}

/// Encode a float column. Exact: every value decodes to the same `f64` bits.
pub fn encode_float(values: &[f64]) -> EncodedData {
    let as_raw = || {
        let data = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        raw(DataType::Float64, data)
    };
    let Some(digits) = fixed_point_digits(values) else {
        return as_raw();
    };
    let factor = 10f64.powi(digits);
    let scaled: Vec<i64> = values
        .iter()
        .map(|&x| (x * factor).round() as i64)
        .collect();
    let inner = encode_int(&scaled).expect("fixed-point values fit in int32");
    if inner.data.len() >= values.len() * 8 {
        return as_raw();
    }
    let mut encoding = vec![Encoding::FixedPoint {
        factor,
        src_type: DataType::Float64 as i32,
    }];
    encoding.extend(inner.encoding);
    EncodedData {
        encoding,
        data: inner.data,
    }
}

/// Encode a string column as a `StringArray`.
pub fn encode_str<S: AsRef<str>>(values: &[S]) -> anyhow::Result<EncodedData> {
    let mut index_of: HashMap<&str, u32> = HashMap::new();
    let mut strings: Vec<&str> = Vec::new();
    let mut indices = Vec::with_capacity(values.len());
    for value in values {
        let value = value.as_ref();
        let index = *index_of.entry(value).or_insert_with(|| {
            strings.push(value);
            (strings.len() - 1) as u32
        });
        indices.push(index);
    }
    encode_string_table(&strings, &indices)
}

/// Encode a string column given as a table of strings plus the index of each row's
/// string, as in [`StringTable`](crate::document::StringTable). The table may contain
/// duplicates and unused strings: only the strings in use are stored, in order of
/// first use, so the result is the same as [`encode_str`] on the expanded column.
pub fn encode_string_table<S: AsRef<str>>(
    strings: &[S],
    indices: &[u32],
) -> anyhow::Result<EncodedData> {
    // Renumber table entries in order of first use, merging duplicate strings.
    let mut renumbered: Vec<Option<i64>> = vec![None; strings.len()];
    let mut index_of: HashMap<&str, i64> = HashMap::new();
    let mut string_data = String::new();
    let mut offsets = vec![0i64];
    let mut new_indices = Vec::with_capacity(indices.len());
    for &i in indices {
        let slot = renumbered.get_mut(i as usize).ok_or_else(|| {
            anyhow::anyhow!(
                "string index {i} is out of range for a table of {}",
                strings.len()
            )
        })?;
        let index = match *slot {
            Some(index) => index,
            None => {
                let value = strings[i as usize].as_ref();
                let next = index_of.len() as i64;
                let index = *index_of.entry(value).or_insert_with(|| {
                    string_data.push_str(value);
                    offsets.push(string_data.len() as i64);
                    next
                });
                *slot = Some(index);
                index
            }
        };
        new_indices.push(index);
    }
    let indices = new_indices;
    anyhow::ensure!(
        i32::try_from(string_data.len()).is_ok(),
        "string column is too large for BinaryCIF ({} bytes of distinct strings)",
        string_data.len()
    );
    let offsets = encode_int(&offsets)?;
    let indices = encode_int(&indices)?;
    Ok(EncodedData {
        encoding: vec![Encoding::StringArray {
            data_encoding: indices.encoding,
            string_data,
            offset_encoding: offsets.encoding,
            offsets: offsets.data,
        }],
        data: indices.data,
    })
}

/// Encode a mask (0 present, 1 `.`, 2 `?` per row). Returns `None` if every value
/// is present, since BinaryCIF then omits the mask.
pub fn encode_mask(mask: &[u8]) -> anyhow::Result<Option<EncodedData>> {
    if let Some(&v) = mask.iter().find(|&&v| v > 2) {
        anyhow::bail!("invalid mask value {v}: expected 0, 1, or 2");
    }
    if mask.iter().all(|&v| v == 0) {
        return Ok(None);
    }
    let values: Vec<i64> = mask.iter().map(|&v| v as i64).collect();
    encode_int(&values).map(Some)
}

fn raw(data_type: DataType, data: Vec<u8>) -> EncodedData {
    EncodedData {
        encoding: vec![Encoding::ByteArray {
            data_type: data_type as i32,
        }],
        data: ByteBuf::from(data),
    }
}

fn delta_step(origin: i32) -> Encoding {
    Encoding::Delta {
        origin,
        src_type: DataType::Int32 as i32,
    }
}

fn run_length_step(src_size: i32) -> Encoding {
    Encoding::RunLength {
        src_size,
        src_type: DataType::Int32 as i32,
    }
}

/// Delta-encode int32 values: the origin is the first value and the first delta is 0.
/// `None` if the column is empty or a difference does not fit in int32.
fn delta(values: &[i64]) -> Option<(i32, Vec<i64>)> {
    let &first = values.first()?;
    let mut out = Vec::with_capacity(values.len());
    out.push(0);
    for pair in values.windows(2) {
        let d = pair[1] - pair[0];
        if !INT32_RANGE.contains(&d) {
            return None;
        }
        out.push(d);
    }
    Some((first as i32, out))
}

/// Run-length encode as value/count pairs.
fn run_length(values: &[i64]) -> Vec<i64> {
    let mut out = Vec::new();
    let mut iter = values.iter();
    let Some(&first) = iter.next() else {
        return out;
    };
    let (mut value, mut count) = (first, 1i64);
    for &v in iter {
        if v == value {
            count += 1;
        } else {
            out.extend([value, count]);
            (value, count) = (v, 1);
        }
    }
    out.extend([value, count]);
    out
}

/// Store int32 values in the smallest of: 1- or 2-byte elements (with
/// `IntegerPacking` if some values need continuation parts) or plain 4-byte int32.
fn pack(values: &[i64], mut steps: Vec<Encoding>) -> EncodedData {
    let unsigned = values.iter().all(|&v| v >= 0);
    let mut best: Option<(usize, usize)> = None; // (width, parts)
    for width in [1, 2] {
        let parts = values
            .iter()
            .map(|&v| packed_parts(v, width, unsigned))
            .sum();
        if best.is_none_or(|(w, p)| parts * width < p * w) {
            best = Some((width, parts));
        }
    }
    let (width, parts) = best.expect("two widths tried");
    if parts * width >= values.len() * 4 {
        let data: Vec<u8> = values
            .iter()
            .flat_map(|&v| (v as i32).to_le_bytes())
            .collect();
        steps.push(Encoding::ByteArray {
            data_type: DataType::Int32 as i32,
        });
        return EncodedData {
            encoding: steps,
            data: ByteBuf::from(data),
        };
    }

    let (upper, lower) = limits(width, unsigned);
    let mut data = Vec::with_capacity(parts * width);
    let mut push = |part: i64| {
        if width == 1 {
            data.push(part as u8);
        } else {
            data.extend((part as u16).to_le_bytes());
        }
    };
    for &v in values {
        let mut v = v;
        if v >= 0 {
            while v >= upper {
                push(upper);
                v -= upper;
            }
        } else {
            while v <= lower {
                push(lower);
                v -= lower;
            }
        }
        push(v);
    }
    if parts > values.len() {
        steps.push(Encoding::IntegerPacking {
            byte_count: width as i32,
            is_unsigned: unsigned,
            src_size: values.len() as i32,
        });
    }
    let data_type = match (width, unsigned) {
        (1, false) => DataType::Int8,
        (1, true) => DataType::Uint8,
        (2, false) => DataType::Int16,
        _ => DataType::Uint16,
    };
    steps.push(Encoding::ByteArray {
        data_type: data_type as i32,
    });
    EncodedData {
        encoding: steps,
        data: ByteBuf::from(data),
    }
}

/// The largest and smallest element values, which also mark a continuing value.
fn limits(width: usize, unsigned: bool) -> (i64, i64) {
    match (width, unsigned) {
        (1, true) => (0xFF, 0),
        (1, false) => (0x7F, -0x80),
        (2, true) => (0xFFFF, 0),
        _ => (0x7FFF, -0x8000),
    }
}

/// How many elements `IntegerPacking` needs for `v`.
fn packed_parts(v: i64, width: usize, unsigned: bool) -> usize {
    let (upper, lower) = limits(width, unsigned);
    if v >= 0 {
        (v / upper) as usize + 1
    } else {
        // Only reached for signed packing, where `lower` is negative.
        (v / lower) as usize + 1
    }
}

/// The fewest decimal digits `d` such that every value equals
/// `round(x * 10^d) / 10^d` exactly and the scaled values fit in int32.
fn fixed_point_digits(values: &[f64]) -> Option<i32> {
    if values.is_empty() {
        return None;
    }
    (0..=MAX_FIXED_POINT_DIGITS).find(|&digits| {
        let factor = 10f64.powi(digits);
        values.iter().all(|&x| {
            // Check what the decoder will compute from the stored integer (so -0.0,
            // which becomes the integer 0, is not considered exact).
            let scaled = (x * factor).round();
            scaled.abs() <= i32::MAX as f64
                && (scaled as i64 as f64 / factor).to_bits() == x.to_bits()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::typed::{decode_typed, Numbers};

    fn ints(encoded: &EncodedData) -> Vec<i64> {
        decode_typed(&encoded.data, &encoded.encoding)
            .unwrap()
            .into_i64("test")
            .unwrap()
    }

    fn kinds(encoded: &EncodedData) -> Vec<&'static str> {
        encoded
            .encoding
            .iter()
            .map(|e| match e {
                Encoding::StringArray { .. } => "StringArray",
                Encoding::ByteArray { .. } => "ByteArray",
                Encoding::IntegerPacking { .. } => "IntegerPacking",
                Encoding::Delta { .. } => "Delta",
                Encoding::RunLength { .. } => "RunLength",
                Encoding::FixedPoint { .. } => "FixedPoint",
                Encoding::IntervalQuantization { .. } => "IntervalQuantization",
            })
            .collect()
    }

    #[test]
    fn integer_round_trips_cover_every_chain() {
        let cases: Vec<Vec<i64>> = vec![
            vec![],
            vec![5],
            (1..=1000).collect(),                          // Delta + RunLength
            vec![7; 500],                                  // RunLength
            (0..300).map(|i| (i * 37) % 101).collect(),    // plain 1-byte
            (0..300).map(|i| i * 1000 - 70_000).collect(), // Delta
            vec![0, 127, 128, 255, 256, 70_000, 1 << 20],  // unsigned packing
            vec![
                -128,
                -129,
                127,
                -70_000,
                5,
                i32::MIN as i64,
                i32::MAX as i64,
            ],
            vec![0, u32::MAX as i64], // raw uint32
        ];
        for values in cases {
            let encoded = encode_int(&values).unwrap();
            assert_eq!(ints(&encoded), values, "chain {:?}", kinds(&encoded));
        }
    }

    #[test]
    fn picks_compact_chains() {
        // 1..=1000 delta-encodes to [0, 1, 1, ...] and run-length encodes to the pairs
        // (0, 1) and (1, 999). Packing 999 in unsigned bytes takes 255, 255, 255, 234.
        let ids: Vec<i64> = (1..=1000).collect();
        let encoded = encode_int(&ids).unwrap();
        assert_eq!(
            kinds(&encoded),
            ["Delta", "RunLength", "IntegerPacking", "ByteArray"]
        );
        assert_eq!(encoded.data.len(), 7);
        assert_eq!(
            kinds(&encode_int(&[3; 50]).unwrap()),
            ["RunLength", "ByteArray"]
        );
        assert_eq!(
            kinds(&encode_int(&[1, 300, 2]).unwrap()),
            ["IntegerPacking", "ByteArray"]
        );
    }

    #[test]
    fn rejects_integers_outside_bcif_range() {
        assert!(encode_int(&[u32::MAX as i64 + 1]).is_err());
        assert!(encode_int(&[-1, i32::MAX as i64 + 1]).is_err());
    }

    #[test]
    fn floats_use_fewest_exact_digits() {
        let coords = [17.047, -16.967, 15.685, 0.0, 100.5];
        let encoded = encode_float(&coords);
        assert!(matches!(
            encoded.encoding[0],
            Encoding::FixedPoint { factor, .. } if factor == 1000.0
        ));
        let decoded = decode_typed(&encoded.data, &encoded.encoding).unwrap();
        assert_eq!(decoded, Numbers::Float(coords.to_vec()));
    }

    #[test]
    fn inexact_floats_stay_raw() {
        for values in [
            vec![std::f64::consts::PI, 1.0],
            vec![f64::NAN, 1.0],
            vec![f64::INFINITY],
            vec![-0.0],
            vec![1e300],
        ] {
            let encoded = encode_float(&values);
            assert_eq!(kinds(&encoded), ["ByteArray"], "{values:?}");
            let Numbers::Float(decoded) = decode_typed(&encoded.data, &encoded.encoding).unwrap()
            else {
                panic!("expected floats")
            };
            let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&decoded), bits(&values));
        }
    }

    #[test]
    fn string_table_matches_expanded_strings() {
        // Duplicates ("A" twice) and an unused entry ("unused") in the table.
        let strings = ["unused", "A", "B", "A"];
        let indices = [1, 2, 3, 3, 1];
        let expanded: Vec<&str> = indices.iter().map(|&i| strings[i as usize]).collect();
        let from_table = encode_string_table(&strings, &indices).unwrap();
        let from_strings = encode_str(&expanded).unwrap();
        assert_eq!(from_table.data, from_strings.data);
        let Encoding::StringArray { string_data, .. } = &from_table.encoding[0] else {
            panic!("expected StringArray")
        };
        assert_eq!(string_data, "AB");
        let decoded =
            crate::encoding::decoders::decode_encoded(&from_table.data, &from_table.encoding)
                .unwrap();
        assert_eq!(decoded, expanded);
        assert!(encode_string_table(&strings, &[4]).is_err());
    }

    #[test]
    fn mask_is_omitted_when_all_present() {
        assert!(encode_mask(&[0, 0, 0]).unwrap().is_none());
        assert_eq!(
            ints(&encode_mask(&[0, 1, 2, 2]).unwrap().unwrap()),
            [0, 1, 2, 2]
        );
        assert!(encode_mask(&[3]).is_err());
    }
}
