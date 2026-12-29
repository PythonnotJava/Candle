//! Interactive previews run on the iframe thread to access a canvas. Give
//! the host a bounded opportunity to interrupt loops even without a Worker.
//! Only browser playground builds pay for this pass. Normal SDK output and
//! programs which run in terminable console Workers stay unchanged.
use wasm_encoder::{
    reencode::{Error, Reencode, utils},
    *,
};
use wasmparser::{Parser, Payload, TypeRef};

struct Watchdog {
    clock: u32,
    counter: u32,
}

impl Reencode for Watchdog {
    type Error = std::convert::Infallible;

    fn parse_global_section(
        &mut self,
        globals: &mut GlobalSection,
        section: wasmparser::GlobalSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        utils::parse_global_section(self, globals, section)?;
        self.counter += globals.len();
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(16384),
        );
        Ok(())
    }

    fn parse_function_body(
        &mut self,
        code: &mut CodeSection,
        func: wasmparser::FunctionBody<'_>,
    ) -> Result<(), Error<Self::Error>> {
        use Instruction::*;
        let mut f = self.new_function_with_parsed_locals(&func)?;
        let mut reader = func.get_operators_reader()?;
        while !reader.eof() {
            let op = self.parse_instruction(&mut reader)?;
            f.instruction(&op);
            if matches!(op, Loop(_)) {
                let c = self.counter;
                for op in [
                    GlobalGet(c),
                    I32Const(1),
                    I32Sub,
                    GlobalSet(c),
                    GlobalGet(c),
                    I32Eqz,
                    If(BlockType::Empty),
                    I32Const(16384),
                    GlobalSet(c),
                    Call(self.clock),
                    Drop,
                    End,
                ] {
                    f.instruction(&op);
                }
            }
        }
        code.function(&f);
        Ok(())
    }
}

/// The linked browser runtime imports a monotonic clock. During preview the
/// iframe wraps it with a per-event deadline. Do not add any new imports.
pub fn preview(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let (mut clock, mut function, mut counter) = (None, 0, 0);
    for section in Parser::new(0).parse_all(bytes) {
        if let Payload::ImportSection(imports) = section.map_err(|e| e.to_string())? {
            for item in imports {
                let item = item.map_err(|e| e.to_string())?;
                match item.ty {
                    TypeRef::Func(_) => {
                        if item.name == "emscripten_get_now" {
                            clock = Some(function);
                        }
                        function += 1;
                    }
                    TypeRef::Global(_) => counter += 1,
                    _ => {}
                }
            }
            break;
        }
    }
    let mut pass = Watchdog {
        clock: clock.ok_or("browser clock unavailable")?,
        counter,
    };
    let mut result = Module::new();
    pass.parse_core_module(&mut result, Parser::new(0), bytes)
        .map_err(|e| e.to_string())?;
    let out = result.finish();
    wasmparser::Validator::new()
        .validate_all(&out)
        .map_err(|e| e.to_string())?;
    Ok(out)
}
