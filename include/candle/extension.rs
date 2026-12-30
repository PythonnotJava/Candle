// Include inside the package adapter. The same Rust kernels back both link modes.
#[allow(dead_code)]
mod abi {
    include!(concat!(env!("CANDLE_ROOT"), "/include/candle/abi.rs"));
}
use abi::*;
#[allow(dead_code)]
impl Host {
    fn output<T>(&self, dst: Obj, kind: u32, value: &[T]) -> Obj {
        unsafe { (self.store)(self.ctx, dst, kind, value.as_ptr().cast(), value.len()) }
    }
    fn text(&self, s: &str) -> Obj {
        self.output(std::ptr::null_mut(), TEXT, s.as_bytes())
    }
    fn error(&self, kind: u32, s: &str) -> Obj {
        self.output(std::ptr::null_mut(), kind, s.as_bytes())
    }
    fn string(&self, obj: Obj) -> &str {
        let v = unsafe { (self.view)(self.ctx, obj, TEXT) };
        if v.data.is_null() {
            self.error(INVALID, "Expected String");
            return "";
        }
        std::str::from_utf8(unsafe { std::slice::from_raw_parts(v.data, v.len) }).unwrap_or("")
    }
    fn doubles(&self, obj: Obj) -> &[f64] {
        let v = unsafe { (self.view)(self.ctx, obj, DOUBLES) };
        if v.data.is_null() {
            self.error(INVALID, "Expected List<double>");
            return &[];
        }
        unsafe { std::slice::from_raw_parts(v.data.cast(), v.len) }
    }
    fn with_bytes<T>(
        &self,
        obj: Obj,
        start: i64,
        len: i64,
        op: impl FnOnce(&[u8]) -> T,
    ) -> Option<T> {
        fn run<T, F: FnOnce(&[u8]) -> T>(
            api: &Host,
            obj: Obj,
            start: i64,
            len: i64,
            f: F,
        ) -> Option<T> {
            unsafe extern "C" fn visit<T, F: FnOnce(&[u8]) -> T>(p: Obj, b: *const u8, n: usize) {
                let (job, result) = unsafe { &mut *p.cast::<(Option<F>, Option<T>)>() };
                if let Some(f) = job.take() {
                    *result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        f(unsafe { std::slice::from_raw_parts(b, n) })
                    }))
                    .ok();
                }
            }
            let mut data = (Some(f), None::<T>);
            unsafe { (api.read)(obj, start, len, visit::<T, F>, (&raw mut data).cast()) };
            data.1
        }
        run(self, obj, start, len, op)
    }
    // Only pass owned data to the closure. The GC can run while the caller is parked.
    fn parked<F: FnOnce() -> String>(&self, f: F) -> String {
        unsafe extern "C" fn run<F: FnOnce() -> String>(p: Obj) {
            let (job, result) = unsafe { &mut *p.cast::<(Option<F>, Option<String>)>() };
            if let Some(f) = job.take() {
                *result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok();
            }
        }
        let mut data = (Some(f), None::<String>);
        unsafe { (self.blocking)(run::<F>, (&raw mut data).cast()) };
        data.1.unwrap_or_default()
    }
}
#[cfg(not(feature = "plugin"))]
unsafe extern "C" {
    fn candle_rt_extension_v1() -> *const Host;
}
#[cfg(not(feature = "plugin"))]
macro_rules! ty {
    (I) => {
        i64
    };
    (D) => {
        f64
    };
    (B) => {
        bool
    };
    ($other:ident) => {
        Obj
    };
}
macro_rules! input {
    ($api:expr,$a:ident,S) => {
        $api.string($a)
    };
    ($api:expr,$a:ident,F) => {
        $api.doubles($a)
    };
    ($api:expr,$a:ident,$other:ident) => {
        $a
    };
}
macro_rules! finish {
    ($api:expr,$v:ident,S) => {
        $api.text(&$v)
    };
    ($api:expr,$v:ident,$other:ident) => {
        $v
    };
}
#[cfg(feature = "plugin")]
macro_rules! take {
    ($x:expr,I) => {
        if $x.kind == INT {
            $x.bits as i64
        } else {
            return false;
        }
    };
    ($x:expr,D) => {
        match $x.kind {
            DOUBLE => f64::from_bits($x.bits),
            INT => $x.bits as i64 as f64,
            _ => return false,
        }
    };
    ($x:expr,B) => {
        if $x.kind == BOOL {
            $x.bits != 0
        } else {
            return false;
        }
    };
    ($x:expr,$other:ident) => {
        if $x.kind == OBJECT {
            $x.bits as Obj
        } else {
            return false;
        }
    };
}
#[cfg(feature = "plugin")]
macro_rules! send {
    ($v:ident,I) => {
        Slot {
            kind: INT,
            bits: $v as u64,
        }
    };
    ($v:ident,D) => {
        Slot {
            kind: DOUBLE,
            bits: $v.to_bits(),
        }
    };
    ($v:ident,B) => {
        Slot {
            kind: BOOL,
            bits: $v as u64,
        }
    };
    ($v:ident,$other:ident) => {
        Slot {
            kind: OBJECT,
            bits: 0,
        }
    };
}
macro_rules! bind {
    ($pkg:ident; $($name:ident($($a:ident:$t:ident),*) -> $r:ident;)*)=>{
        #[cfg(not(feature="plugin"))]
        mod exports {
            use super::*;
            $(
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name($($a:ty!($t)),*) -> ty!($r) {
                let api=unsafe{&*candle_rt_extension_v1()};
                let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
                    let value=$pkg::$name(api,$(input!(api,$a,$t)),*);
                    finish!(api,value,$r)
                }));
                result.unwrap_or_else(|_|{api.error(INVALID,"Native extension panicked");Default::default()})
            }
            )*
        }
        #[cfg(feature="plugin")]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn candle_extension_v1(host:*const Host,name:*const u8,len:usize,arguments:*const Slot,n:usize,out:*mut Slot)->bool {
            let api=unsafe{&*host};
            let name=std::str::from_utf8(unsafe{std::slice::from_raw_parts(name,len)}).unwrap_or("");
            let args=unsafe{std::slice::from_raw_parts(arguments,n)};
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                match (name,args) {
                    $((stringify!($name),[$($a),*])=>{
                        $(let $a=take!($a,$t);)*
                        let value=$pkg::$name(api,$(input!(api,$a,$t)),*);
                        let _answer=finish!(api,value,$r);
                        unsafe{*out=send!(_answer,$r)};
                        true
                    })*
                    _=>false
                }
            })).unwrap_or(false)
        }
    }
}
