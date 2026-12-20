//! Typed decoding of numeric BinaryCIF encoding chains.
//!
//! Integers stay integers through `ByteArray`, `IntegerPacking`, `Delta`, and
//! `RunLength`, and only `FixedPoint` and `IntervalQuantization` turn them into
//! floats. This avoids a round trip through `f64` and the extra copies that come
//! with it.

use crate::encoding::Encoding;
use anyhow::Context;

/// Values partway through, or at the end of, a numeric decoding chain.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Numbers {
    Int(Vec<i64>),
    Float(Vec<f64>),
}

impl Numbers {
    pub(crate) fn into_f64(self) -> Vec<f64> {
        match self {
            Numbers::Int(v) => v.into_iter().map(|x| x as f64).collect(),
            Numbers::Float(v) => v,
        }
    }

    /// Integers, checking that float values (if any) are whole numbers.
    pub(crate) fn into_i64(self, what: &str) -> anyhow::Result<Vec<i64>> {
        match self {
            Numbers::Int(v) => Ok(v),
            Numbers::Float(v) => v
                .into_iter()
                .map(|x| {
                    anyhow::ensure!(
                        x.is_finite()
                            && x.fract() == 0.0
                            && x >= i64::MIN as f64
                            && x <= i64::MAX as f64,
                        "{} contains non-integer value {}",
                        what,
                        x
                    );
                    Ok(x as i64)
                })
                .collect(),
        }
    }
}

/// Decode a numeric encoding chain. Descriptors are stored outermost first, so
/// transformations are undone from the `ByteArray` base back toward the first.
pub(crate) fn decode_typed(data: &[u8], encoding: &[Encoding]) -> anyhow::Result<Numbers> {
    let Some(base) = encoding
        .iter()
        .rposition(|e| matches!(e, Encoding::ByteArray { .. }))
    else {
        anyhow::bail!("Encoding chain has no ByteArray base")
    };
    let Encoding::ByteArray { data_type } = encoding[base] else {
        unreachable!()
    };
    let mut values = byte_array(data, data_type)?;
    for step in encoding[..base].iter().rev() {
        values = match step {
            Encoding::Delta { origin, .. } => delta(values, *origin)?,
            Encoding::RunLength { src_size, .. } => run_length(values, *src_size)?,
            Encoding::FixedPoint { factor, .. } => {
                anyhow::ensure!(
                    factor.is_finite() && *factor != 0.0,
                    "FixedPoint factor must be finite and non-zero"
                );
                Numbers::Float(match values {
                    Numbers::Int(v) => v.into_iter().map(|x| x as f64 / factor).collect(),
                    Numbers::Float(v) => v.into_iter().map(|x| x / factor).collect(),
                })
            }
            Encoding::IntervalQuantization {
                min,
                max,
                num_steps,
                ..
            } => interval_quantization(values, *min, *max, *num_steps)?,
            Encoding::IntegerPacking {
                byte_count,
                is_unsigned,
                src_size,
            } => integer_packing(values, *byte_count, *is_unsigned, *src_size)?,
            Encoding::ByteArray { .. } => unreachable!(),
            Encoding::StringArray { .. } => {
                anyhow::bail!("Nested StringArray encoding is unsupported")
            }
        };
    }
    Ok(values)
}

#[allow(clippy::manual_is_multiple_of)] // Keep compatibility with Rust versions before is_multiple_of stabilized.
fn byte_array(data: &[u8], data_type: i32) -> anyhow::Result<Numbers> {
    fn ints<const N: usize>(data: &[u8], f: impl Fn([u8; N]) -> i64) -> Numbers {
        Numbers::Int(data.as_chunks::<N>().0.iter().map(|c| f(*c)).collect())
    }
    let width = match data_type {
        1 | 4 => 1,
        2 | 5 => 2,
        3 | 6 | 32 => 4,
        33 => 8,
        _ => anyhow::bail!("Unsupported data type: {}", data_type),
    };
    anyhow::ensure!(
        data.len() % width == 0,
        "ByteArray length {} is not divisible by element width {}",
        data.len(),
        width
    );
    Ok(match data_type {
        1 => ints::<1>(data, |b| i8::from_le_bytes(b) as i64),
        2 => ints::<2>(data, |b| i16::from_le_bytes(b) as i64),
        3 => ints::<4>(data, |b| i32::from_le_bytes(b) as i64),
        4 => ints::<1>(data, |b| b[0] as i64),
        5 => ints::<2>(data, |b| u16::from_le_bytes(b) as i64),
        6 => ints::<4>(data, |b| u32::from_le_bytes(b) as i64),
        32 => Numbers::Float(
            data.as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c) as f64)
                .collect(),
        ),
        33 => Numbers::Float(
            data.as_chunks::<8>()
                .0
                .iter()
                .map(|c| f64::from_le_bytes(*c))
                .collect(),
        ),
        _ => unreachable!(),
    })
}

fn delta(values: Numbers, origin: i32) -> anyhow::Result<Numbers> {
    Ok(match values {
        Numbers::Int(v) => {
            let mut current = origin as i64;
            let mut out = Vec::with_capacity(v.len());
            for x in v {
                current = current.checked_add(x).context("Delta value overflow")?;
                out.push(current);
            }
            Numbers::Int(out)
        }
        Numbers::Float(v) => {
            let mut current = origin as f64;
            Numbers::Float(
                v.into_iter()
                    .map(|x| {
                        current += x;
                        current
                    })
                    .collect(),
            )
        }
    })
}

#[allow(clippy::manual_is_multiple_of)]
fn run_length(values: Numbers, src_size: i32) -> anyhow::Result<Numbers> {
    fn expand<T: Copy>(
        pairs: &[T],
        count: impl Fn(T) -> Option<usize>,
        src_size: usize,
    ) -> anyhow::Result<Vec<T>> {
        anyhow::ensure!(
            pairs.len() % 2 == 0,
            "RunLength input must contain value/count pairs"
        );
        let mut out = Vec::with_capacity(src_size.min(super::MAX_PREALLOC));
        for pair in pairs.as_chunks::<2>().0 {
            let n = count(pair[1]).context("RunLength count is invalid")?;
            anyhow::ensure!(
                n <= src_size - out.len(),
                "RunLength output exceeds srcSize"
            );
            out.extend(std::iter::repeat_n(pair[0], n));
        }
        anyhow::ensure!(
            out.len() == src_size,
            "RunLength output size {} does not match srcSize {}",
            out.len(),
            src_size
        );
        Ok(out)
    }
    anyhow::ensure!(src_size >= 0, "RunLength srcSize must be non-negative");
    let src_size = src_size as usize;
    Ok(match values {
        Numbers::Int(v) => Numbers::Int(expand(&v, |c| usize::try_from(c).ok(), src_size)?),
        Numbers::Float(v) => Numbers::Float(expand(
            &v,
            |c| (c.is_finite() && c >= 0.0 && c.fract() == 0.0).then_some(c as usize),
            src_size,
        )?),
    })
}

fn interval_quantization(
    values: Numbers,
    min: f64,
    max: f64,
    num_steps: i32,
) -> anyhow::Result<Numbers> {
    anyhow::ensure!(
        min.is_finite() && max.is_finite() && max >= min && num_steps > 1,
        "Invalid IntervalQuantization parameters"
    );
    let delta = (max - min) / (num_steps as f64 - 1.0);
    let bins = values.into_i64("IntervalQuantization input")?;
    bins.into_iter()
        .map(|x| {
            anyhow::ensure!(
                x >= 0 && x < num_steps as i64,
                "IntervalQuantization bin is out of range"
            );
            Ok(min + x as f64 * delta)
        })
        .collect::<anyhow::Result<_>>()
        .map(Numbers::Float)
}

fn integer_packing(
    values: Numbers,
    byte_count: i32,
    is_unsigned: bool,
    src_size: i32,
) -> anyhow::Result<Numbers> {
    anyhow::ensure!(src_size >= 0, "IntegerPacking srcSize must be non-negative");
    let packed = values.into_i64("IntegerPacking input")?;
    // Reinterpret each packed element at the declared width and signedness, as if it
    // had been read from the raw byte stream. Each arm is monomorphized so the
    // reinterpretation inlines into the loops.
    let out = match (byte_count, is_unsigned) {
        (1, true) => unpack(packed, |v| v as u8 as i64, 0xFF, 0xFF, is_unsigned)?,
        (1, false) => unpack(packed, |v| v as u8 as i8 as i64, 0x7F, -0x80, is_unsigned)?,
        (2, true) => unpack(packed, |v| v as u16 as i64, 0xFFFF, 0xFFFF, is_unsigned)?,
        (2, false) => unpack(
            packed,
            |v| v as u16 as i16 as i64,
            0x7FFF,
            -0x8000,
            is_unsigned,
        )?,
        _ => anyhow::bail!("Unsupported byte count for IntegerPacking: {}", byte_count),
    };
    anyhow::ensure!(
        out.len() == src_size as usize,
        "IntegerPacking output size {} does not match srcSize {}",
        out.len(),
        src_size
    );
    Ok(Numbers::Int(out))
}

/// Undo IntegerPacking: a run of `upper` (or `lower`) parts continues a value, and the
/// first other part ends it.
fn unpack(
    mut packed: Vec<i64>,
    reinterpret: impl Fn(i64) -> i64,
    upper: i64,
    lower: i64,
    is_unsigned: bool,
) -> anyhow::Result<Vec<i64>> {
    for v in packed.iter_mut() {
        *v = reinterpret(*v);
    }
    // Fast path: no continuation parts, so every part is a whole value.
    if !packed.iter().any(|&v| v == upper || v == lower) {
        return Ok(packed);
    }
    let (min, max) = if is_unsigned {
        (0, u32::MAX as i64)
    } else {
        (i32::MIN as i64, i32::MAX as i64)
    };
    let mut out = Vec::with_capacity(packed.len());
    let mut value: i64 = 0;
    let mut open = false;
    for part in packed {
        value += part;
        anyhow::ensure!(
            (min..=max).contains(&value),
            "IntegerPacking value overflow"
        );
        if part == upper || part == lower {
            open = true;
        } else {
            out.push(value);
            value = 0;
            open = false;
        }
    }
    anyhow::ensure!(!open, "IntegerPacking ends with an incomplete value");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::decoders;

    fn packing(byte_count: i32, is_unsigned: bool, src_size: i32) -> Encoding {
        Encoding::IntegerPacking {
            byte_count,
            is_unsigned,
            src_size,
        }
    }

    #[test]
    fn huge_src_size_is_checked_before_it_is_reserved() {
        // srcSize comes from the file; a mismatch must be an error, not a huge reserve.
        let pairs = Numbers::Int(vec![7, 3]);
        assert!(run_length(pairs, i32::MAX).is_err());
        assert!(decoders::decode_run_length(vec![7.0, 3.0], i32::MAX).is_err());
        assert!(decoders::decode_integer_packing(&[1, 2], 1, true, i32::MAX).is_err());
    }

    #[test]
    fn integer_packing_matches_byte_stream_decoder() {
        let cases: [(&[u8], i32, bool); 4] = [
            (&[0x7F, 0x02, 0x80, 0xFF, 0x05], 1, false),
            (&[0xFF, 0x01, 0x03], 1, true),
            (&[0xFF, 0x7F, 0x01, 0x00, 0x00, 0x80, 0xFE, 0xFF], 2, false),
            (&[0xFF, 0xFF, 0x02, 0x00], 2, true),
        ];
        for (bytes, byte_count, is_unsigned) in cases {
            let expected =
                decoders::decode_integer_packing(bytes, byte_count, is_unsigned, 0).unwrap_err();
            // Find the real size from the byte-stream decoder's error-free run.
            let size = (0..16)
                .find(|&n| {
                    decoders::decode_integer_packing(bytes, byte_count, is_unsigned, n).is_ok()
                })
                .unwrap_or_else(|| panic!("no valid size: {expected}"));
            let reference =
                decoders::decode_integer_packing(bytes, byte_count, is_unsigned, size).unwrap();
            let data_type = match (byte_count, is_unsigned) {
                (1, false) => 1,
                (1, true) => 4,
                (2, false) => 2,
                _ => 5,
            };
            let typed = decode_typed(
                bytes,
                &[
                    packing(byte_count, is_unsigned, size),
                    Encoding::ByteArray { data_type },
                ],
            )
            .unwrap();
            assert_eq!(typed.into_f64(), reference);
        }
    }

    #[test]
    fn integers_stay_integers_until_fixed_point() {
        let data: Vec<u8> = [1i32, 1, 2].iter().flat_map(|x| x.to_le_bytes()).collect();
        let chain = [
            Encoding::Delta {
                origin: 10,
                src_type: 3,
            },
            Encoding::ByteArray { data_type: 3 },
        ];
        assert_eq!(
            decode_typed(&data, &chain).unwrap(),
            Numbers::Int(vec![11, 12, 14])
        );
        let chain = [
            Encoding::FixedPoint {
                factor: 10.0,
                src_type: 33,
            },
            Encoding::ByteArray { data_type: 3 },
        ];
        assert_eq!(
            decode_typed(&data, &chain).unwrap(),
            Numbers::Float(vec![0.1, 0.1, 0.2])
        );
    }

    #[test]
    fn malformed_inputs_are_rejected() {
        // IntegerPacking that ends mid-value.
        assert!(decode_typed(
            &[0x7F],
            &[packing(1, false, 1), Encoding::ByteArray { data_type: 1 }]
        )
        .is_err());
        // RunLength with a negative count.
        assert!(decode_typed(
            &[1, 0xFF],
            &[
                Encoding::RunLength {
                    src_size: 1,
                    src_type: 3
                },
                Encoding::ByteArray { data_type: 1 }
            ]
        )
        .is_err());
        // IntervalQuantization bin out of range.
        assert!(decode_typed(
            &[5],
            &[
                Encoding::IntervalQuantization {
                    min: 0.0,
                    max: 1.0,
                    num_steps: 2,
                    src_type: 33
                },
                Encoding::ByteArray { data_type: 4 }
            ]
        )
        .is_err());
    }
}
