//! Scalar operations keep Candle integers at 64 bits. No conversion through JS Number.
use super::*;

impl Emitter<'_> {
    pub(super) fn emit(&mut self, i: &I) -> Result<(), String> {
        match *i {
            I::ExceptionHas { result } if self.link.scalar => {
                self.i32(0);
                self.set(result)
            }
            I::ConstInt { result, value } => {
                self.i64(value);
                self.set(result)
            }
            I::ConstDouble { result, value } => {
                self.op(W::F64Const(value.into()));
                self.set(result)
            }
            I::ConstChar { result, value } => {
                self.i32(value as i32);
                self.set(result)
            }
            I::ConstBool { result, value } => {
                self.i32(value as i32);
                self.set(result)
            }
            I::ConstNull { result } => {
                self.i32(0);
                self.set(result)
            }
            I::ConstString { result, ref value } => {
                let p = self.bytes(value.as_bytes());
                self.i32(p as i32);
                self.i64(value.len() as i64);
                self.call("candle_rt_string_from_utf8")?;
                self.set(result);
            }
            I::ConstFunction {
                ref function,
                result,
            } => {
                self.ptr(&format!("#fn:{function}"))?;
                self.i64(0);
                self.i64(0);
                self.call("candle_rt_closure_new")?;
                self.set(result);
            }
            I::Load { local, result } => {
                self.load_local(local);
                self.set(result)
            }
            I::Store { local, value } => {
                self.get(value);
                self.store_local(local)
            }
            I::StaticLoad { ref name, result } => {
                self.i32(self.link.statics[name] as i32);
                self.op(match val(self.ty(result)) {
                    V::I64 => W::I64Load(mem(0)),
                    V::F64 => W::F64Load(mem(0)),
                    _ => W::I32Load(mem(0)),
                });
                self.set(result)
            }
            I::StaticStore { ref name, value } => {
                self.i32(self.link.statics[name] as i32);
                self.get(value);
                self.op(match val(self.ty(value)) {
                    V::I64 => W::I64Store(mem(0)),
                    V::F64 => W::F64Store(mem(0)),
                    _ => W::I32Store(mem(0)),
                })
            }
            I::IntToDouble { operand, result } => {
                self.get(operand);
                self.op(W::F64ConvertI64S);
                self.set(result)
            }
            I::IntToChar { operand, result } => {
                self.get(operand);
                self.op(W::I32WrapI64);
                self.set(result)
            }
            I::CharToInt { operand, result } => {
                self.get(operand);
                self.op(W::I64ExtendI32S);
                self.set(result)
            }
            I::Unary {
                operand,
                result,
                operator,
            } => {
                match operator {
                    U::Positive => self.get(operand),
                    U::Not => {
                        self.get(operand);
                        self.op(W::I32Eqz)
                    }
                    U::BitwiseNot => {
                        self.get(operand);
                        self.i64(-1);
                        self.op(W::I64Xor)
                    }
                    U::Negate if self.ty(result) == T::Double => {
                        self.get(operand);
                        self.op(W::F64Neg)
                    }
                    U::Negate => {
                        self.i64(0);
                        self.get(operand);
                        self.op(W::I64Sub)
                    }
                    _ => return Err("unlowered unary mutation".into()),
                }
                self.set(result)
            }
            I::Binary {
                result,
                left,
                right,
                operator,
            } => self.binary(result, left, right, operator)?,
            I::CheckedIntDivide {
                result,
                left,
                right,
            } => self.binary(result, left, right, B::Divide)?,
            I::CheckedIntRemainder {
                result,
                left,
                right,
            } => self.binary(result, left, right, B::Remainder)?,
            I::Phi { .. } => {} // parallel copies live on incoming edges
            I::StdCall {
                result,
                ref symbol,
                ref arguments,
                list_type_id,
            } => {
                for &v in arguments {
                    self.get(v)
                }
                if list_type_id != 0 && result.is_some_and(|r| self.ty(r) == T::Ptr) {
                    self.i32(list_type_id as i32)
                }
                self.call(symbol)?;
                if let Some(r) = result {
                    self.set(r)
                }
            }
            I::Call {
                result: Some(dst),
                ref function,
                ref arguments,
            } if function == "td_f32"
                && arguments.len() == 1
                && self.ty(arguments[0]) == T::Double
                && self.ty(dst) == T::Double =>
            {
                self.get(arguments[0]);
                self.op(W::F32DemoteF64);
                self.op(W::F64PromoteF32);
                self.set(dst);
            }
            I::Call {
                result: Some(dst),
                ref function,
                ref arguments,
            } if self.link.inline.contains_key(function) && arguments.len() == 2 => {
                self.binary(dst, arguments[0], arguments[1], self.link.inline[function])?;
            }
            I::Call {
                result,
                ref function,
                ref arguments,
            } => {
                for &v in arguments {
                    self.get(v)
                }
                match function.as_str() {
                    "mathAbs" => self.op(W::F64Abs),
                    "mathCeil" => self.op(W::F64Ceil),
                    "mathFloor" => self.op(W::F64Floor),
                    "mathSqrt" => self.op(W::F64Sqrt),
                    "print" => self.call(match self.ty(arguments[0]) {
                        T::Int => "candle_rt_print_int",
                        T::Bool => "candle_rt_print_bool",
                        T::Char => "candle_rt_print_char",
                        T::Double => "candle_rt_print_double",
                        T::String => "candle_rt_print_string",
                        _ => "candle_rt_print_exception",
                    })?,
                    name => self.call(match name {
                        "chr" => "candle_rt_chr",
                        "ord" => "candle_rt_ord",
                        "typeOf" => "candle_rt_type_of",
                        "identical" => "candle_rt_identical",
                        "isSubClass" => "candle_rt_is_subclass",
                        "now" => "candle_rt_now",
                        "sleep" => "candle_rt_sleep",
                        "unimplemented" => "candle_rt_unimplemented",
                        "mathSin" => "candle_rt_math_sin",
                        "mathCos" => "candle_rt_math_cos",
                        "mathPow" => "candle_rt_math_pow",
                        "mathLog" => "candle_rt_math_log",
                        "mathExp" => "candle_rt_math_exp",
                        "jsonGetInt" => "candle_ext_json_get_int",
                        "jsonGetString" => "candle_ext_json_get_string",
                        "Exception__toString" => "candle_rt_exception_to_string",
                        n => n,
                    })?,
                }
                if let Some(r) = result {
                    self.set(r)
                } else if self.link.returns_value.contains(function)
                    || matches!(
                        function.as_str(),
                        "mathAbs"
                            | "mathCeil"
                            | "mathFloor"
                            | "mathSqrt"
                            | "mathCos"
                            | "mathSin"
                            | "mathLog"
                            | "mathExp"
                            | "mathPow"
                            | "now"
                            | "chr"
                            | "ord"
                            | "typeOf"
                            | "identical"
                            | "isSubClass"
                    )
                {
                    self.op(W::Drop)
                }
            }
            _ => runtime::emit(self, i)?,
        }
        Ok(())
    }

    fn binary(&mut self, dst: u32, a: u32, b: u32, op: B) -> Result<(), String> {
        use B::*;
        self.get(a);
        self.get(b);
        match (self.ty(a), op) {
            (T::String, Equal | NotEqual) => {
                self.call("candle_rt_string_equal")?;
                if op == NotEqual {
                    self.op(W::I32Eqz)
                }
            }
            (T::Double, Power) => self.call("candle_rt_double_pow")?,
            (T::Double, FloorDivide) => self.call("candle_rt_double_floordiv")?,
            (T::Double, Remainder) => self.call("cw_float_remainder")?,
            (T::Int, Divide) => self.call("candle_rt_int_divide")?,
            (T::Int, Remainder) => self.call("candle_rt_int_remainder")?,
            (T::Int, FloorDivide) => self.call("candle_rt_int_floordiv")?,
            (T::Int, Power) => self.call("candle_rt_int_pow")?,
            (t, op) => self.op(match (val(t), op) {
                (V::I64, Add) => W::I64Add,
                (V::I64, Subtract) => W::I64Sub,
                (V::I64, Multiply) => W::I64Mul,
                (V::I64, BitwiseAnd) => W::I64And,
                (V::I64, BitwiseOr) => W::I64Or,
                (V::I64, BitwiseXor) => W::I64Xor,
                (V::I64, ShiftLeft) => W::I64Shl,
                (V::I64, ShiftRight) => W::I64ShrS,
                (V::I64, UnsignedShiftRight) => W::I64ShrU,
                (V::I64, Less) => W::I64LtS,
                (V::I64, LessEqual) => W::I64LeS,
                (V::I64, Greater) => W::I64GtS,
                (V::I64, GreaterEqual) => W::I64GeS,
                (V::I64, Equal) => W::I64Eq,
                (V::I64, NotEqual) => W::I64Ne,
                (V::F64, Add) => W::F64Add,
                (V::F64, Subtract) => W::F64Sub,
                (V::F64, Multiply) => W::F64Mul,
                (V::F64, Divide) => W::F64Div,
                (V::F64, Less) => W::F64Lt,
                (V::F64, LessEqual) => W::F64Le,
                (V::F64, Greater) => W::F64Gt,
                (V::F64, GreaterEqual) => W::F64Ge,
                (V::F64, Equal) => W::F64Eq,
                (V::F64, NotEqual) => W::F64Ne,
                (V::I32, Less) => W::I32LtU,
                (V::I32, LessEqual) => W::I32LeU,
                (V::I32, Greater) => W::I32GtU,
                (V::I32, GreaterEqual) => W::I32GeU,
                (V::I32, Equal) => W::I32Eq,
                (V::I32, NotEqual) => W::I32Ne,
                (V::I32, LogicalAnd) => W::I32And,
                (V::I32, LogicalOr) => W::I32Or,
                _ => return Err(format!("invalid CIR binary expression {t:?} {op:?}")),
            }),
        }
        self.set(dst);
        Ok(())
    }
}
