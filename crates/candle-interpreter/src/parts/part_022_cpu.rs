fn cpu_values(value: &Value) -> Result<Vec<f64>, RuntimeError> {
    let bad_type = || RuntimeError::typed("TypeAssertionError", "Expected List<double>");
    let Value::List(items) = value else {
        return Err(bad_type());
    };
    items
        .borrow()
        .iter()
        .map(|item| match item {
            Value::Double(x) => Ok(*x),
            Value::Int(x) => Ok(*x as f64),
            _ => Err(bad_type()),
        })
        .collect()
}

fn call_cpu(name: &str, args: &[Value]) -> Result<Value, RuntimeError> {
    match (name, args) {
        ("stdCpuArch", []) => Ok(Value::String(candle_cpu::ARCH.to_owned())),
        ("stdCpuLogicalCores", []) => Ok(Value::Int(candle_cpu::logical_cores() as i64)),
        ("stdCpuFeatures", []) => Ok(Value::list(
            candle_cpu::features()
                .iter()
                .map(|&s| Value::String(s.to_owned()))
                .collect(),
        )),
        ("stdCpuHas", [Value::String(feature)]) => Ok(Value::Bool(candle_cpu::has(feature))),
        ("stdCpuBackend", []) => Ok(Value::String(candle_cpu::backend().to_owned())),
        ("stdCpuLanes", []) => Ok(Value::Int(candle_cpu::lanes() as i64)),
        ("stdCpuSum", [a]) => Ok(Value::Double(candle_cpu::sum(&cpu_values(a)?))),
        ("stdCpuNonzeroIndices", [a]) => {
            let mut indices = Vec::new();
            candle_cpu::for_each_nonzero(&cpu_values(a)?, |i, _| {
                indices.push(Value::Int(i as i64))
            });
            Ok(Value::list(indices))
        }
        ("stdCpuDot" | "stdCpuSquaredDistance", [a, b]) => {
            let (a, b) = (cpu_values(a)?, cpu_values(b)?);
            if a.len() != b.len() {
                return Err(RuntimeError::typed(
                    "RangeError",
                    "CPU kernel requires equal lengths",
                ));
            }
            Ok(Value::Double(if name == "stdCpuDot" {
                candle_cpu::dot(&a, &b)
            } else {
                candle_cpu::squared_distance(&a, &b)
            }))
        }
        ("stdCpuAdd" | "stdCpuSub" | "stdCpuMul" | "stdCpuDiv", [a, b]) => {
            let (a, b) = (cpu_values(a)?, cpu_values(b)?);
            if a.len() != b.len() {
                return Err(RuntimeError::typed(
                    "RangeError",
                    "CPU kernel requires equal lengths",
                ));
            }
            let mut out = vec![0.0; a.len()];
            match name {
                "stdCpuAdd" => candle_cpu::add_into(&mut out, &a, &b),
                "stdCpuSub" => candle_cpu::sub_into(&mut out, &a, &b),
                "stdCpuMul" => candle_cpu::mul_into(&mut out, &a, &b),
                _ => candle_cpu::div_into(&mut out, &a, &b),
            };
            Ok(Value::list(out.into_iter().map(Value::Double).collect()))
        }
        ("stdCpuScale", [a, Value::Double(factor)]) => {
            let a = cpu_values(a)?;
            let mut out = vec![0.0; a.len()];
            candle_cpu::scale_into(&mut out, &a, *factor);
            Ok(Value::list(out.into_iter().map(Value::Double).collect()))
        }
        ("stdCpuScale", [a, Value::Int(factor)]) => {
            let a = cpu_values(a)?;
            let mut out = vec![0.0; a.len()];
            candle_cpu::scale_into(&mut out, &a, *factor as f64);
            Ok(Value::list(out.into_iter().map(Value::Double).collect()))
        }
        ("stdCpuAxpy", [y, factor, x]) => {
            let factor = match factor {
                Value::Double(v) => *v,
                Value::Int(v) => *v as f64,
                _ => return Err(RuntimeError::typed("TypeAssertionError", "Expected double")),
            };
            let (y, x) = (cpu_values(y)?, cpu_values(x)?);
            if y.len() != x.len() {
                return Err(RuntimeError::typed(
                    "RangeError",
                    "CPU kernel requires equal lengths",
                ));
            }
            let mut out = vec![0.0; y.len()];
            candle_cpu::axpy_into(&mut out, &y, factor, &x);
            Ok(Value::list(out.into_iter().map(Value::Double).collect()))
        }
        ("stdCpuFill", [Value::Int(length), value]) => {
            let value = match value {
                Value::Double(v) => *v,
                Value::Int(v) => *v as f64,
                _ => return Err(RuntimeError::typed("TypeAssertionError", "Expected double")),
            };
            if *length < 0 {
                return Err(RuntimeError::typed(
                    "RangeError",
                    "CPU fill requires a non-negative length",
                ));
            }
            let capacity_error = || {
                RuntimeError::typed("RangeError", "CPU fill size exceeds available capacity")
            };
            let length = usize::try_from(*length).map_err(|_| capacity_error())?;
            // Reserve the final list, whose Value slots are larger than f64s.
            let mut out = Vec::new();
            out.try_reserve_exact(length).map_err(|_| capacity_error())?;
            out.resize(length, Value::Double(value));
            Ok(Value::list(out))
        }
        ("stdCpuAbs", [a]) => {
            let a = cpu_values(a)?;
            let mut out = vec![0.0; a.len()];
            candle_cpu::abs_into(&mut out, &a);
            Ok(Value::list(out.into_iter().map(Value::Double).collect()))
        }
        ("stdCpuSqrt", [a]) => {
            let a = cpu_values(a)?;
            let mut out = vec![0.0; a.len()];
            candle_cpu::sqrt_into(&mut out, &a);
            Ok(Value::list(out.into_iter().map(Value::Double).collect()))
        }
        ("stdCpuClamp", [a, low, high]) => {
            let low = match low {
                Value::Double(v) => *v,
                Value::Int(v) => *v as f64,
                _ => return Err(RuntimeError::typed("TypeAssertionError", "Expected double")),
            };
            let high = match high {
                Value::Double(v) => *v,
                Value::Int(v) => *v as f64,
                _ => return Err(RuntimeError::typed("TypeAssertionError", "Expected double")),
            };
            if low.is_nan() || high.is_nan() || low > high {
                return Err(RuntimeError::typed("RangeError", "CPU clamp requires ordered bounds"));
            }
            let a = cpu_values(a)?;
            let mut out = vec![0.0; a.len()];
            candle_cpu::clamp_into(&mut out, &a, low, high);
            Ok(Value::list(out.into_iter().map(Value::Double).collect()))
        }
        ("stdCpuPopCount", [Value::Int(x)]) => {
            Ok(Value::Int(candle_cpu::popcount(*x as u64) as i64))
        }
        ("stdCpuLeadingZeros", [Value::Int(x)]) => Ok(Value::Int(x.leading_zeros() as i64)),
        ("stdCpuTrailingZeros", [Value::Int(x)]) => Ok(Value::Int(x.trailing_zeros() as i64)),
        ("stdCpuRotateLeft", [Value::Int(x), Value::Int(n)]) => {
            Ok(Value::Int(x.rotate_left(*n as u32)))
        }
        ("stdCpuRotateRight", [Value::Int(x), Value::Int(n)]) => {
            Ok(Value::Int(x.rotate_right(*n as u32)))
        }
        ("stdCpuReverseBits", [Value::Int(x)]) => Ok(Value::Int(x.reverse_bits())),
        ("stdCpuByteSwap", [Value::Int(x)]) => Ok(Value::Int(x.swap_bytes())),
        _ => Err(RuntimeError::typed(
            "TypeAssertionError",
            "Invalid Cpu arguments",
        )),
    }
}

#[cfg(test)]
mod cpu_dispatch_tests {
    use super::*;

    #[test]
    fn cpu_dot_accepts_aliases_and_reports_length_errors() {
        let a = Value::list(vec![Value::Double(0.5), Value::Double(-2.0)]);
        let result = call_stdlib("stdCpuDot", &[a.clone(), a.clone()])
            .unwrap()
            .unwrap();
        assert_eq!(result, Value::Double(4.25));
        let err = call_stdlib("stdCpuDot", &[a, Value::list(vec![])])
            .unwrap()
            .unwrap_err();
        assert!(
            matches!(err.value, Some(Value::TypedException { class, .. }) if class == "RangeError")
        );
    }
}
