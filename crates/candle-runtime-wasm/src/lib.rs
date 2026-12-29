//! Static runtime selected only for modules importing the WebAssembly ABI.
//! Linking this archive instead of the base archive keeps ordinary binaries small.
use candle_runtime::{CandleObject, package_ffi::*};
macro_rules! abi {
    (W)=>{*mut CandleObject};(K)=>{*mut CandleObject};
    (L)=>{*mut CandleObject};
    (I)=>{i64}; (D)=>{f64}; (B)=>{bool}; (S)=>{*mut CandleObject}; (O)=>{*mut CandleObject};
}
macro_rules! arg {
    (W,$x:ident) => {
        unsafe {
            resource::<candle_wasm::Resource>($x)
                .unwrap_or_else(|| candle_wasm::Resource::invalid())
        }
    };
    (K,$x:ident) => {
        &|slot, a, b| unsafe { dispatch($x, slot, a, b) }
    };
    (L,$x:ident) => {
        // A guest may re-enter Candle and mutate the original argument list.
        &unsafe { slots($x) }.to_vec()
    };
    (O,$x:ident) => {
        unsafe { storage($x) }
    };
    (S,$x:ident) => {
        &unsafe { string($x) }
    };
    ($k:ident,$x:ident) => {
        $x
    };
}
macro_rules! result {
    (W,$x:ident) => {
        managed($x)
    };
    (S,$x:ident) => {
        text($x)
    };
    ($k:ident,$x:ident) => {
        $x
    };
}
macro_rules! bind {
    ($pkg:ident; $($name:ident($($a:ident:$t:ident),*) -> $r:ident;)*)=>{
        $(
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name($($a:abi!($t)),*)->abi!($r) {
            let value=$pkg::$name($(arg!($t,$a)),*);
            result!($r,value)
        }
        )*
    };
}
candle_wasm::wasm_abi!(bind);
