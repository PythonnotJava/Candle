//! Run the same package kernels as native ellipsis calls, without a process-global handle table.
use super::{RuntimeError, Value};
use std::rc::Rc;

/// Convert interpreter scalars to the native numeric slot representation.
fn slots(values: &[Value], floating: bool) -> Vec<u64> {
    values
        .iter()
        .map(|v| match v {
            Value::Int(x) if floating => (*x as f64).to_bits(),
            Value::Int(x) => *x as u64,
            Value::Double(x) => x.to_bits(),
            _ => 0,
        })
        .collect()
}

macro_rules! value {
    (Z,$v:ident) => {
        Value::NativeZlib($v)
    };
    (W,$v:ident) => {
        Value::NativeWasm($v)
    };
    (K,$v:ident) => {
        $v
    };
    (L,$v:ident) => {
        Value::List($v)
    };
    (F,$v:ident) => {
        Value::List($v)
    };
    (O,$v:ident) => {
        Value::NativeBytes($v)
    };
    (S,$v:ident) => {
        Value::String($v)
    };
    (B,$v:ident) => {
        Value::Bool($v)
    };
    (D,$v:ident) => {
        Value::Double($v)
    };
    (I,$v:ident) => {
        Value::Int($v)
    };
}
macro_rules! argument {
    (Z,$x:ident) => {
        $x.as_ref()
    };
    (W,$x:ident) => {
        $x.as_ref()
    };
    (L,$x:ident) => {
        &slots(&$x.borrow(), false)
    };
    (F,$x:ident) => {
        &slots(&$x.borrow(), true)
    };
    (O,$x:ident) => {
        $x.as_ref()
    };
    (S,$x:ident) => {
        $x.as_str()
    };
    ($k:ident,$x:ident) => {
        *$x
    };
}
macro_rules! input {
    (K, $v:ident, $dispatch:ident) => {
        &|slot, a, b| $dispatch($v, slot, a, b)
    };
    ($t:ident, $v:ident, $dispatch:ident) => {
        argument!($t, $v)
    };
}
macro_rules! output {
    (Z,$x:ident) => {
        Value::NativeZlib(Rc::new($x))
    };
    (W,$x:ident) => {
        Value::NativeWasm(Rc::new($x))
    };
    (O,$x:ident) => {
        Value::NativeBytes(Rc::new($x))
    };
    ($k:ident,$x:ident) => {
        value!($k, $x)
    };
}

/// Dispatch only declarations imported from an external package.
pub(super) fn call(
    vm: &mut super::Interpreter<'_, '_>,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, RuntimeError>> {
    let vm = std::cell::RefCell::new(vm);
    let thrown = std::cell::RefCell::new(None);
    let dispatch = |cb: &Value, slot: i64, a: i64, b: i64| -> Result<i64, String> {
        match vm
            .borrow_mut()
            .invoke_callback(cb, vec![Value::Int(slot), Value::Int(a), Value::Int(b)])
        {
            Ok(Value::Int(n)) => Ok(n),
            Ok(_) => Err("host callback must return int".into()),
            Err(e) => {
                *thrown.borrow_mut() = Some(e);
                Err("host function threw".into())
            }
        }
    };
    macro_rules! bind {
        ($pkg:ident; $($func:ident($($a:ident:$t:ident),*) -> $r:ident;)*)=>{
            match name {
                $(stringify!($func)=>{
                    let [$(value!($t,$a)),*]=args else {
                        return Some(Err(RuntimeError::new(format!("Invalid arguments to {name}"))));
                    };
                    let result=$pkg::$func($(input!($t,$a,dispatch)),*);
                    if let Some(e)=thrown.borrow_mut().take(){return Some(Err(e));}
                    return Some(Ok(output!($r,result)));
                })*
                _=>{}
            }
        };
    }
    candle_typed_data::typed_data_abi!(bind);
    candle_typed_data::panum_abi!(bind);
    candle_zlib::zlib_abi!(bind);
    candle_crypto::crypto_abi!(bind);
    use candle_stdlib::{system, system_process};
    candle_stdlib::system_abi!(bind);
    candle_wasm::wasm_abi!(bind);
    None
}
