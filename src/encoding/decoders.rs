use crate::encoding::Encoding;
use anyhow::Context;

/// Decode a BinaryCIF value buffer using its encoding descriptors.
pub fn decode_encoded(data: &[u8], encoding: &[Encoding]) -> anyhow::Result<Vec<String>> {
    if let Some(Encoding::StringArray {
        data_encoding,
        string_data,
        offset_encoding,
        offsets,
    }) = encoding.first()
    {
        let indices = decode_numbers(data, data_encoding)?;
        let offsets = decode_numbers(offsets, offset_encoding)?;
        let indices = to_i32(indices, "StringArray indices")?;
        let offsets = to_i32(offsets, "StringArray offsets")?;
        return decode_string_array(&indices, &offsets, string_data);
    }
    Ok(decode_numbers(data, encoding)?
        .into_iter()
        .map(|v| v.to_string())
        .collect())
}

/// Decode a numeric encoding chain. Descriptors are stored outermost first, so
/// transformations are undone from the final descriptor back toward the first.
pub(crate) fn decode_numbers(data: &[u8], encoding: &[Encoding]) -> anyhow::Result<Vec<f64>> {
    let Some(base) = encoding
        .iter()
        .rposition(|e| matches!(e, Encoding::ByteArray { .. }))
    else {
        anyhow::bail!("Encoding chain has no ByteArray base")
    };
    let Encoding::ByteArray { data_type } = encoding[base] else {
        unreachable!()
    };
    let mut values = decode_byte_array(data, data_type)?;
    for step in encoding[..base].iter().rev() {
        values = match step {
            Encoding::Delta { origin, .. } => decode_delta(values, *origin),
            Encoding::RunLength { src_size, .. } => decode_run_length(values, *src_size)?,
            Encoding::FixedPoint { factor, .. } => {
                anyhow::ensure!(
                    factor.is_finite() && *factor != 0.0,
                    "FixedPoint factor must be finite and non-zero"
                );
                decode_fixed_point(values, *factor)
            }
            Encoding::IntervalQuantization {
                min,
                max,
                num_steps,
                ..
            } => decode_interval_quantization(values, *min, *max, *num_steps)?,
            Encoding::IntegerPacking {
                byte_count,
                is_unsigned,
                src_size,
            } => {
                // IntegerPacking transforms a byte stream, so it must be the base-adjacent step.
                let ints = to_i32(values, "IntegerPacking input")?;
                let packed: Vec<u8> = if *byte_count == 1 {
                    ints.into_iter().map(|v| v as u8).collect()
                } else if *byte_count == 2 {
                    ints.into_iter()
                        .flat_map(|v| (v as u16).to_le_bytes())
                        .collect()
                } else {
                    anyhow::bail!("Unsupported byte count for IntegerPacking: {}", byte_count);
                };
                decode_integer_packing(&packed, *byte_count, *is_unsigned, *src_size)?
            }
            Encoding::ByteArray { .. } => unreachable!(),
            Encoding::StringArray { .. } => {
                anyhow::bail!("Nested StringArray encoding is unsupported")
            }
        };
    }
    Ok(values)
}

fn to_i32(values: Vec<f64>, what: &str) -> anyhow::Result<Vec<i32>> {
    values
        .into_iter()
        .map(|v| {
            anyhow::ensure!(
                v.is_finite() && v.fract() == 0.0 && v >= i32::MIN as f64 && v <= i32::MAX as f64,
                "{} contains a non-i32 value",
                what
            );
            Ok(v as i32)
        })
        .collect()
}

#[allow(clippy::manual_is_multiple_of)] // Keep compatibility with Rust versions before is_multiple_of stabilized.
pub fn decode_byte_array(data: &[u8], data_type: i32) -> anyhow::Result<Vec<f64>> {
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
    match data_type {
        1 => Ok(data.iter().map(|&x| x as i8 as f64).collect()), // Int8
        2 => {
            let mut result = Vec::with_capacity(data.len() / 2);
            for chunk in data.as_chunks::<2>().0 {
                result.push(i16::from_le_bytes([chunk[0], chunk[1]]) as f64);
            }
            Ok(result)
        } // Int16
        3 => {
            let mut result = Vec::with_capacity(data.len() / 4);
            for chunk in data.as_chunks::<4>().0 {
                result.push(i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f64);
            }
            Ok(result)
        } // Int32
        4 => Ok(data.iter().map(|&x| x as f64).collect()),       // Uint8
        5 => {
            let mut result = Vec::with_capacity(data.len() / 2);
            for chunk in data.as_chunks::<2>().0 {
                result.push(u16::from_le_bytes([chunk[0], chunk[1]]) as f64);
            }
            Ok(result)
        } // Uint16
        6 => {
            let mut result = Vec::with_capacity(data.len() / 4);
            for chunk in data.as_chunks::<4>().0 {
                result.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f64);
            }
            Ok(result)
        } // Uint32
        32 => {
            let mut result = Vec::with_capacity(data.len() / 4);
            for chunk in data.as_chunks::<4>().0 {
                result.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f64);
            }
            Ok(result)
        } // Float32
        33 => {
            let mut result = Vec::with_capacity(data.len() / 8);
            for chunk in data.as_chunks::<8>().0 {
                result.push(f64::from_le_bytes([
                    chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
                ]));
            }
            Ok(result)
        } // Float64
        _ => anyhow::bail!("Unsupported data type: {}", data_type),
    }
}

#[allow(dead_code)]
pub fn decode_delta(data: Vec<f64>, origin: i32) -> Vec<f64> {
    let mut current = origin as f64;
    let mut result = Vec::with_capacity(data.len());
    for val in data {
        current += val;
        result.push(current);
    }
    result
}

#[allow(dead_code)]
#[allow(clippy::manual_is_multiple_of)]
pub fn decode_run_length(data: Vec<f64>, src_size: i32) -> anyhow::Result<Vec<f64>> {
    anyhow::ensure!(src_size >= 0, "RunLength srcSize must be non-negative");
    anyhow::ensure!(
        data.len() % 2 == 0,
        "RunLength input must contain value/count pairs"
    );
    let mut result = Vec::with_capacity(src_size as usize);
    for chunk in data.as_chunks::<2>().0 {
        let value = chunk[0];
        anyhow::ensure!(
            chunk[1].is_finite() && chunk[1] >= 0.0 && chunk[1].fract() == 0.0,
            "RunLength count is invalid"
        );
        let count = chunk[1] as usize;
        anyhow::ensure!(
            count <= src_size as usize - result.len(),
            "RunLength output exceeds srcSize"
        );
        for _ in 0..count {
            result.push(value);
        }
    }
    anyhow::ensure!(
        result.len() == src_size as usize,
        "RunLength output size {} does not match srcSize {}",
        result.len(),
        src_size
    );
    Ok(result)
}

#[allow(dead_code)]
pub fn decode_fixed_point(data: Vec<f64>, factor: f64) -> Vec<f64> {
    data.into_iter().map(|x| x / factor).collect()
}

#[allow(dead_code)]
pub fn decode_interval_quantization(
    data: Vec<f64>,
    min: f64,
    max: f64,
    num_steps: i32,
) -> anyhow::Result<Vec<f64>> {
    anyhow::ensure!(
        min.is_finite() && max.is_finite() && max >= min && num_steps > 1,
        "Invalid IntervalQuantization parameters"
    );
    let delta = (max - min) / (num_steps as f64 - 1.0);
    data.into_iter()
        .map(|x| {
            anyhow::ensure!(
                x.is_finite() && x.fract() == 0.0 && x >= 0.0 && x < num_steps as f64,
                "IntervalQuantization bin is out of range"
            );
            Ok(min + x * delta)
        })
        .collect()
}

#[allow(dead_code)]
pub fn decode_integer_packing(
    data: &[u8],
    byte_count: i32,
    is_unsigned: bool,
    src_size: i32,
) -> anyhow::Result<Vec<f64>> {
    anyhow::ensure!(src_size >= 0, "IntegerPacking srcSize must be non-negative");
    let mut result = Vec::with_capacity(src_size as usize);
    let mut i = 0;

    if is_unsigned {
        let limit = match byte_count {
            1 => 0xFFu32,
            2 => 0xFFFFu32,
            _ => anyhow::bail!("Unsupported byte count for IntegerPacking: {}", byte_count),
        };

        while i < data.len() {
            let mut value: u32 = 0;
            loop {
                let val = match byte_count {
                    1 => data[i] as u32,
                    2 => {
                        if i + 1 >= data.len() {
                            anyhow::bail!("Unexpected end of data in IntegerPacking");
                        }
                        u16::from_le_bytes([data[i], data[i + 1]]) as u32
                    }
                    _ => unreachable!(),
                };
                i += byte_count as usize;
                value = value
                    .checked_add(val)
                    .context("IntegerPacking value overflow")?;
                if val != limit {
                    break;
                }
                anyhow::ensure!(
                    i < data.len(),
                    "IntegerPacking ends with an incomplete value"
                );
            }
            result.push(value as f64);
        }
    } else {
        let pos_limit = match byte_count {
            1 => 0x7Fi32,
            2 => 0x7FFFi32,
            _ => anyhow::bail!("Unsupported byte count for IntegerPacking: {}", byte_count),
        };
        let neg_limit = -pos_limit - 1;

        while i < data.len() {
            let mut value: i32 = 0;
            loop {
                let val = match byte_count {
                    1 => data[i] as i8 as i32,
                    2 => {
                        if i + 1 >= data.len() {
                            anyhow::bail!("Unexpected end of data in IntegerPacking");
                        }
                        i16::from_le_bytes([data[i], data[i + 1]]) as i32
                    }
                    _ => unreachable!(),
                };
                i += byte_count as usize;
                value = value
                    .checked_add(val)
                    .context("IntegerPacking value overflow")?;
                if val != pos_limit && val != neg_limit {
                    break;
                }
                anyhow::ensure!(
                    i < data.len(),
                    "IntegerPacking ends with an incomplete value"
                );
            }
            result.push(value as f64);
        }
    }

    anyhow::ensure!(
        result.len() == src_size as usize,
        "IntegerPacking output size {} does not match srcSize {}",
        result.len(),
        src_size
    );
    Ok(result)
}

#[allow(dead_code)]
pub fn decode_string_array(
    indices: &[i32],
    offsets: &[i32],
    string_data: &str,
) -> anyhow::Result<Vec<String>> {
    anyhow::ensure!(!offsets.is_empty(), "StringArray offsets are empty");
    let mut result = Vec::with_capacity(indices.len());
    for &idx in indices {
        if idx == -1 {
            result.push(".".to_string()); // Standard CIF null/unknown placeholder
            continue;
        }
        if idx == -2 {
            result.push("?".to_string()); // Standard CIF omitted placeholder
            continue;
        }

        anyhow::ensure!(
            idx >= 0 && (idx as usize) + 1 < offsets.len(),
            "StringArray index {} is out of range",
            idx
        );
        let start = usize::try_from(offsets[idx as usize])?;
        let end = usize::try_from(offsets[idx as usize + 1])?;
        anyhow::ensure!(
            start <= end && end <= string_data.len(),
            "StringArray offsets are out of bounds"
        );
        result.push(
            string_data
                .get(start..end)
                .context("StringArray offset is not on a UTF-8 boundary")?
                .to_string(),
        );
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[test]
    fn byte_array_rejects_partial_element() {
        assert!(decode_byte_array(&[1, 2, 3], 2).is_err());
    }

    #[test]
    fn run_length_rejects_malformed_pairs_and_sizes() {
        assert!(decode_run_length(vec![1.0], 1).is_err());
        assert!(decode_run_length(vec![1.0, 2.0], 1).is_err());
    }

    #[test]
    fn string_array_rejects_bad_indices_and_offsets() {
        assert!(decode_string_array(&[2], &[0, 1], "a").is_err());
        assert!(decode_string_array(&[0], &[0, 9], "a").is_err());
    }

    #[test]
    fn decoding_chain_applies_delta_after_byte_array() {
        let chain = vec![
            Encoding::Delta {
                origin: 10,
                src_type: 3,
            },
            Encoding::ByteArray { data_type: 3 },
        ];
        assert_eq!(
            decode_encoded(&[1, 0, 0, 0, 2, 0, 0, 0], &chain).unwrap(),
            vec!["11", "13"]
        );
    }

    #[test]
    fn decoding_chain_handles_integer_packing_run_length_and_delta() {
        let chain = vec![
            Encoding::Delta {
                origin: 0,
                src_type: 3,
            },
            Encoding::RunLength {
                src_size: 4,
                src_type: 3,
            },
            Encoding::IntegerPacking {
                byte_count: 1,
                is_unsigned: false,
                src_size: 2,
            },
            Encoding::ByteArray { data_type: 4 },
        ];
        assert_eq!(
            decode_encoded(&[1, 4], &chain).unwrap(),
            vec!["1", "2", "3", "4"]
        );
    }

    #[test]
    fn decoding_string_array_with_encoded_indices_and_offsets() {
        let chain = vec![Encoding::StringArray {
            data_encoding: vec![Encoding::ByteArray { data_type: 4 }],
            string_data: "aAB".to_string(),
            offset_encoding: vec![Encoding::ByteArray { data_type: 4 }],
            offsets: serde_bytes::ByteBuf::from(vec![0, 1, 3]),
        }];
        assert_eq!(
            decode_encoded(&[0, 1, 0], &chain).unwrap(),
            vec!["a", "AB", "a"]
        );
    }

    #[rstest]
    #[case(vec![0, 1, 255], 1, vec![0.0, 1.0, -1.0])] // Int8
    #[case(vec![1, 0, 255, 255], 2, vec![1.0, -1.0])] // Int16
    #[case(vec![1, 0, 0, 0, 255, 255, 255, 255], 6, vec![1.0, 4294967295.0])] // Uint32
    fn test_decode_byte_array_matrix(
        #[case] data: Vec<u8>,
        #[case] data_type: i32,
        #[case] expected: Vec<f64>,
    ) {
        let decoded = decode_byte_array(&data, data_type).unwrap();
        assert_eq!(decoded, expected);
    }

    #[test]
    fn test_decode_string_array() {
        let string_data = "ABCDEF";
        let offsets = vec![0, 3, 6]; // "ABC", "DEF"
        let indices = vec![0, 1, 0, -1];
        let decoded = decode_string_array(&indices, &offsets, string_data).unwrap();
        assert_eq!(decoded, vec!["ABC", "DEF", "ABC", "."]);
    }

    #[test]
    fn test_decode_integer_packing_signed_8bit() {
        // [127, 127, 10, -127, -127, -5, 42] -> [264, -259, 42]
        let data = vec![127, 127, 10, -128i8 as u8, -128i8 as u8, -5i8 as u8, 42];
        let decoded = decode_integer_packing(&data, 1, false, 3).unwrap();
        assert_eq!(decoded, vec![264.0, -261.0, 42.0]);
    }

    #[test]
    fn test_decode_integer_packing_unsigned_16bit() {
        // [65535, 65535, 10, 42] -> [131080, 42]
        let data = vec![0xFF, 0xFF, 0xFF, 0xFF, 10, 0, 42, 0];
        let decoded = decode_integer_packing(&data, 2, true, 2).unwrap();
        assert_eq!(decoded, vec![131080.0, 42.0]);
    }

    #[test]
    fn test_decode_integer_packing_errors() {
        let data = vec![1, 2, 3];
        // Unexpected end of data for 16-bit packing
        let res = decode_integer_packing(&data, 2, true, 2);
        assert!(res.is_err());

        // Unsupported byte count
        let res = decode_integer_packing(&data, 4, true, 2);
        assert!(res.is_err());
    }

    #[test]
    fn test_decode_byte_array_unsupported() {
        let data = vec![0, 0, 0, 0];
        let res = decode_byte_array(&data, 999);
        assert!(res.is_err());
    }

    #[test]
    fn test_decode_delta() {
        let data = vec![1.0, 1.0, 2.0];
        let decoded = decode_delta(data, 10);
        assert_eq!(decoded, vec![11.0, 12.0, 14.0]);
    }

    #[test]
    fn test_decode_run_length() {
        let data = vec![1.0, 3.0, 2.0, 1.0]; // Three 1s, one 2
        let decoded = decode_run_length(data, 4).unwrap();
        assert_eq!(decoded, vec![1.0, 1.0, 1.0, 2.0]);
    }

    #[test]
    fn test_decode_fixed_point() {
        let data = vec![123.0, 456.0];
        let decoded = decode_fixed_point(data, 100.0);
        assert_eq!(decoded, vec![1.23, 4.56]);
    }

    #[test]
    fn test_decode_interval_quantization() {
        let decoded = decode_interval_quantization(vec![0.0, 100.0], 0.0, 100.0, 101).unwrap();
        assert_eq!(decoded, vec![0.0, 100.0]);
    }

    #[test]
    fn test_decode_byte_array_float32() {
        let val1 = 12.34f32.to_le_bytes();
        let val2 = 56.78f32.to_le_bytes();
        let data = vec![
            val1[0], val1[1], val1[2], val1[3], val2[0], val2[1], val2[2], val2[3],
        ];
        let decoded = decode_byte_array(&data, 32).unwrap();
        assert!((decoded[0] - 12.34f32 as f64).abs() < 1e-6);
        assert!((decoded[1] - 56.78f32 as f64).abs() < 1e-6);
    }

    #[test]
    fn test_decode_integer_packing_errors_unsupported_byte_count_signed() {
        let data = vec![1, 2, 3];
        // Unsupported byte count for signed
        let res = decode_integer_packing(&data, 4, false, 2);
        assert!(res.is_err());
    }

    #[test]
    fn test_decode_integer_packing_unexpected_end_signed() {
        let data = vec![1];
        // Unexpected end for 16-bit signed
        let res = decode_integer_packing(&data, 2, false, 2);
        assert!(res.is_err());
    }

    #[test]
    fn test_decode_integer_packing_signed_16bit() {
        // [32767, 32767, 10, 42] -> [65544, 42]
        let data = vec![0xFF, 0x7F, 0xFF, 0x7F, 10, 0, 42, 0];
        let decoded = decode_integer_packing(&data, 2, false, 2).unwrap();
        assert_eq!(decoded, vec![65544.0, 42.0]);
    }

    #[test]
    fn test_decode_string_array_unknown_placeholders() {
        let string_data = "ABCDEF";
        let offsets = vec![0, 3, 6];
        let indices = vec![0, -1, -2, 1];
        let decoded = decode_string_array(&indices, &offsets, string_data).unwrap();
        assert_eq!(decoded, vec!["ABC", ".", "?", "DEF"]);
    }
}
