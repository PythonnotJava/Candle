impl Interpreter<'_, '_> {
    fn invoke_callback(
        &mut self,
        callback: &Value,
        args: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        match callback {
            Value::Closure { function, captures } => {
                self.call_function_with_captures(function, args, captures.clone())
            }
            Value::Function(name) => self.call_function(name, args),
            Value::Object(id) => self.call_method(*id, "call", args),
            _ => Err(RuntimeError::new("expected a callable value")),
        }
    }

    // This backend models one worker. Grain only changes the user-visible
    // chunk boundaries, never the order of calls or the number of seeds.
    fn call_parallel_primitive(
        &mut self,
        name: &str,
        args: &[Value],
    ) -> Result<Value, RuntimeError> {
        let invalid_args = || RuntimeError::new(format!("invalid arguments to {name}"));
        let [
            Value::Int(start),
            Value::Int(end),
            Value::Int(grain),
            rest @ ..,
        ] = args
        else {
            return Err(invalid_args());
        };
        if *grain < 0 || (name == "stdParallelForChunks" && *grain == 0) {
            return Err(RuntimeError::typed(
                "RangeError",
                "Invalid parallel grain size",
            ));
        }
        match (name, rest) {
            ("stdParallelForRange", [body]) => {
                for index in *start..*end {
                    self.invoke_callback(body, vec![Value::Int(index)])?;
                }
                Ok(Value::Void)
            }
            ("stdParallelForChunks", [body]) => {
                let mut lo = *start;
                while lo < *end {
                    // The half-open interval can span more than i64::MAX
                    // values. Never subtract its endpoints or wrap past end.
                    let hi = lo.saturating_add(*grain).min(*end);
                    self.invoke_callback(body, vec![Value::Int(lo), Value::Int(hi)])?;
                    lo = hi;
                }
                Ok(Value::Void)
            }
            ("stdParallelReduceInt" | "stdParallelReduceDouble", [map, combine, initial]) => {
                let number = |v: Value| match (name, v) {
                    ("stdParallelReduceInt", v @ Value::Int(_)) => Ok(v),
                    ("stdParallelReduceDouble", v @ Value::Double(_)) => Ok(v),
                    ("stdParallelReduceDouble", Value::Int(i)) => Ok(Value::Double(i as f64)),
                    _ => Err(invalid_args()),
                };
                let mut acc = number(initial.clone())?;
                for index in *start..*end {
                    let item = number(self.invoke_callback(map, vec![Value::Int(index)])?)?;
                    acc = number(self.invoke_callback(combine, vec![acc, item])?)?;
                }
                Ok(acc)
            }
            _ => Err(invalid_args()),
        }
    }
}
