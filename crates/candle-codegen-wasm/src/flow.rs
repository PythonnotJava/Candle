//! The block dispatcher also handles the resume points of Candle streams.
//! Phi operands are copied simultaneously on each incoming edge.
use super::*;
use std::borrow::Cow;
use wasm_encoder::Function as Body;

impl Emitter<'_> {
    fn resume(&mut self) -> Result<(), String> {
        let f = self.f;
        if !(f.async_resume || f.generator_resume || f.generator_close) {
            for (n, p) in f.parameters.iter().enumerate() {
                self.op(W::LocalGet(n as u32));
                self.store_local(p.local);
            }
            return Ok(());
        }
        let (getter, state) = match (f.async_resume, f.generator_resume) {
            (true, true) => ("candle_rt_stream_get_slot", "candle_rt_stream_resume_state"),
            (true, false) => ("candle_rt_async_get_slot", "candle_rt_async_state"),
            _ => ("candle_rt_generator_get_slot", "candle_rt_generator_state"),
        };
        for local in &f.locals {
            self.op(W::LocalGet(0));
            if !(f.async_resume
                && f.parameters.first().is_some_and(|p| {
                    p.local == local.id && matches!(p.name.as_str(), "__future" | "__stream")
                }))
            {
                self.i64(local.id as i64);
                self.call(getter)?;
                self.from_slot(local.ty);
            }
            self.store_local(local.id);
        }
        self.op(W::LocalGet(0));
        self.call(state)?;
        self.op(W::I32WrapI64);
        self.op(W::LocalSet(self.pc));
        if f.generator_close {
            let raw = self.temp(V::I32);
            self.op(W::LocalGet(self.pc));
            self.op(W::LocalSet(raw));
            self.i32(-1);
            self.op(W::LocalSet(self.pc));
            for &(state, block) in &f.generator_dispatch {
                self.op(W::LocalGet(raw));
                self.i32(state as i32);
                self.op(W::I32Eq);
                self.op(W::If(BlockType::Empty));
                self.i32(block as i32);
                self.op(W::LocalSet(self.pc));
                self.op(W::End);
            }
        }
        Ok(())
    }

    fn save(&mut self, owner: Option<ValueId>, setter: &str) -> Result<(), String> {
        for local in &self.f.locals {
            if let Some(v) = owner {
                self.get(v)
            } else {
                self.op(W::LocalGet(0))
            }
            self.i64(local.id as i64);
            self.load_local(local.id);
            self.as_slot(local.ty);
            self.call(setter)?;
        }
        Ok(())
    }

    fn edge(&mut self, src: u32, dst: u32, depth: u32, fallthrough: bool) -> Result<(), String> {
        let block = self
            .f
            .blocks
            .get(dst as usize)
            .ok_or("invalid branch target")?;
        for i in &block.instructions {
            if let I::Phi { incoming, .. } = i {
                let (v, _) = incoming
                    .iter()
                    .find(|(_, p)| *p == src)
                    .ok_or("missing phi operand")?;
                self.get(*v);
            }
        }
        for i in block.instructions.iter().rev() {
            if let I::Phi { result, .. } = i {
                self.set(*result);
            }
        }
        if !fallthrough {
            if dst <= src && self.link.target == Target::Shared {
                // Allocation-free loops cooperate with another worker's collection.
                self.op(W::LocalGet(self.poll));
                self.i32(1);
                self.op(W::I32Add);
                self.op(W::LocalTee(self.poll));
                self.i32(4095);
                self.op(W::I32And);
                self.op(W::I32Eqz);
                self.op(W::If(BlockType::Empty));
                self.call("candle_rt_gc_poll")?;
                self.op(W::End);
            }
            self.i32(dst as i32);
            self.op(W::LocalSet(self.pc));
            self.op(W::Br(depth));
        }
        Ok(())
    }

    fn term(&mut self, src: u32, t: &Term, depth: u32) -> Result<(), String> {
        match *t {
            Term::Jump(dst) => return self.edge(src, dst, depth, dst == src + 1),
            Term::Branch {
                condition,
                then_block,
                else_block,
            } => {
                self.get(condition);
                self.op(W::If(BlockType::Empty));
                self.edge(src, then_block, depth + 1, then_block == src + 1)?;
                self.op(W::Else);
                self.edge(src, else_block, depth + 1, else_block == src + 1)?;
                self.op(W::End);
                return Ok(());
            }
            Term::Unreachable => {
                self.op(W::Unreachable);
                return Ok(());
            }
            Term::Return(v) => {
                if let Some(v) = v {
                    self.get(v)
                }
            }
            Term::ExceptionReturn => self.zero(self.f.return_type),
            Term::AsyncSuspend {
                owner,
                awaited,
                resume_block,
            }
            | Term::StreamSuspend {
                owner,
                awaited,
                resume_block,
            } => {
                let stream = matches!(t, Term::StreamSuspend { .. });
                self.save(
                    Some(owner),
                    if stream {
                        "candle_rt_stream_set_slot"
                    } else {
                        "candle_rt_async_set_slot"
                    },
                )?;
                self.get(owner);
                self.get(awaited);
                self.i64(resume_block as i64);
                self.call(if stream {
                    "candle_rt_stream_suspend"
                } else {
                    "candle_rt_async_suspend"
                })?;
                self.op(W::Drop);
            }
            Term::StreamComplete { owner } => {
                self.get(owner);
                self.call("candle_rt_stream_complete")?;
                self.op(W::Drop)
            }
            Term::AsyncFail { owner, error } | Term::StreamFail { owner, error } => {
                self.get(owner);
                self.get(error);
                self.call(if matches!(t, Term::StreamFail { .. }) {
                    "candle_rt_stream_fail"
                } else {
                    "candle_rt_future_fail"
                })?;
                self.op(W::Drop)
            }
            Term::AsyncComplete {
                owner,
                value,
                value_type,
            } => {
                self.get(owner);
                if let Some(v) = value {
                    self.slot(v)
                } else {
                    self.i64(0)
                }
                self.i32(is_ref(value_type) as i32);
                self.call("candle_rt_future_complete")?;
                self.op(W::Drop)
            }
            Term::StreamYield {
                owner,
                value,
                value_type,
                resume_block,
            } => {
                self.save(Some(owner), "candle_rt_stream_set_slot")?;
                self.get(owner);
                self.slot(value);
                self.i32(is_ref(value_type) as i32);
                self.i64(resume_block as i64);
                self.call("candle_rt_stream_yield")?;
                self.op(W::Drop);
            }
            Term::GeneratorYield {
                value,
                resume_block,
            } => {
                self.save(None, "candle_rt_generator_set_slot")?;
                self.op(W::LocalGet(0));
                self.slot(value);
                self.i32(is_ref(self.ty(value)) as i32);
                self.i64(resume_block as i64);
                self.call("candle_rt_generator_yield")?;
            }
            Term::GeneratorComplete => {
                self.op(W::LocalGet(0));
                self.call("candle_rt_generator_complete")?;
                self.op(W::Drop);
                self.i32(0);
            }
        }
        self.end_frame()
    }

    pub(super) fn finish(mut self) -> Result<Body, String> {
        if let Some(body) = fixed::bit_cast(self.f) {
            return Ok(body);
        }
        self.resume()?;
        let n = self.f.blocks.len() as u32;
        let dispatch = n > 1
            || self.f.async_resume
            || self.f.generator_resume
            || self.f.generator_close
            || self
                .f
                .blocks
                .iter()
                .any(|b| matches!(b.terminator, Term::Jump(_) | Term::Branch { .. }));
        if dispatch {
            self.op(W::Loop(BlockType::Empty));
            for _ in 0..=n {
                self.op(W::Block(BlockType::Empty));
            }
            self.op(W::LocalGet(self.pc));
            self.op(W::BrTable(Cow::Owned((0..n).collect()), n));
        }
        let mut constants = HashMap::new();
        for (index, b) in self.f.blocks.iter().enumerate() {
            if b.id as usize != index {
                return Err("non-contiguous CIR blocks".into());
            }
            if dispatch {
                self.op(W::End);
            }
            let mut inlined = false;
            for i in &b.instructions {
                if !self.link.fixed.is_empty() {
                    let pure = std::mem::take(&mut inlined);
                    match i {
                        I::ConstInt { result, value } => {
                            constants.insert(*result, *value);
                        }
                        I::ExceptionHas { result } if pure => {
                            self.i32(0);
                            self.set(*result);
                            continue;
                        }
                        I::Call {
                            function,
                            arguments,
                            result: Some(dst),
                        } if self.fixed_call(function, arguments, *dst, &constants) => {
                            inlined = true;
                            continue;
                        }
                        _ => {}
                    }
                }
                self.emit(i)?;
            }
            self.term(b.id, &b.terminator, n - b.id)?;
        }
        if dispatch {
            self.op(W::End); // invalid/completed continuation
            self.op(W::End);
            self.zero(self.f.return_type);
            self.end_frame()?;
        }
        self.op(W::End);
        let body = std::mem::take(&mut self.code);
        if self.stack {
            let size = (((self.root_count * 4 + 7) & !7) + self.scratch_size + 15) & !15;
            self.op(W::GlobalGet(self.link.sp));
            self.op(W::LocalTee(self.saved_sp));
            self.i32(size as i32);
            self.op(W::I32Sub);
            self.op(W::LocalTee(self.frame));
            self.op(W::GlobalSet(self.link.sp));
            if self.root_count > 0 {
                self.op(W::LocalGet(self.frame));
                self.i32(self.root_count as i32);
                self.call("cw_roots_enter")?;
            }
        }
        let mut fun = Body::new_with_locals_types(self.locals);
        fun.raw(self.code).raw(body);
        Ok(fun)
    }
}
