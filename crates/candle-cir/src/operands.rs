//! Shared CIR def/use information for lowering and backends.

use super::{Instruction, Terminator, ValueId};

impl Instruction {
    /// SSA value defined by this instruction, if any.
    pub fn result(&self) -> Option<ValueId> {
        match self {
            Self::ExceptionHas { result }
            | Self::ExceptionTake { result }
            | Self::ExceptionMatches { result, .. }
            | Self::ConstInt { result, .. }
            | Self::ConstDouble { result, .. }
            | Self::ConstBool { result, .. }
            | Self::ConstChar { result, .. }
            | Self::ConstString { result, .. }
            | Self::ConstNull { result, .. }
            | Self::ConstFunction { result, .. }
            | Self::CellNew { result, .. }
            | Self::CellGet { result, .. }
            | Self::CellSet { result, .. }
            | Self::ClosureNew { result, .. }
            | Self::ClosureCaptureGet { result, .. }
            | Self::StringConcat { result, .. }
            | Self::StringLength { result, .. }
            | Self::StringCodePointAt { result, .. }
            | Self::StringSubstring { result, .. }
            | Self::StringContains { result, .. }
            | Self::StringStartsWith { result, .. }
            | Self::StringEndsWith { result, .. }
            | Self::StringIteratorNew { result, .. }
            | Self::StringIteratorMoveNext { result, .. }
            | Self::StringIteratorCurrent { result, .. }
            | Self::GeneratorNew { result, .. }
            | Self::AsyncFutureNew { result, .. }
            | Self::AsyncAwaitedValue { result, .. }
            | Self::StreamNew { result, .. }
            | Self::StreamRequestNext { result, .. }
            | Self::StreamCurrent { result, .. }
            | Self::GeneratorMoveNext { result, .. }
            | Self::GeneratorCurrent { result, .. }
            | Self::ObjectHash { result, .. }
            | Self::FutureDelayed { result, .. }
            | Self::HttpGet { result, .. }
            | Self::HttpGetResponse { result, .. }
            | Self::HttpPost { result, .. }
            | Self::HttpResponseStatus { result, .. }
            | Self::HttpResponseBody { result, .. }
            | Self::HttpResponseHeader { result, .. }
            | Self::FileOpen { result, .. }
            | Self::FileHandleRead { result, .. }
            | Self::FileHandleReadLine { result, .. }
            | Self::FileHandleReadLines { result, .. }
            | Self::FileHandleReadBytes { result, .. }
            | Self::FileHandleState { result, .. }
            | Self::FileHandleTell { result, .. }
            | Self::FileHandleSeek { result, .. }
            | Self::FileExists { result, .. }
            | Self::FileLength { result, .. }
            | Self::FileLastModified { result, .. }
            | Self::FileReadText { result, .. }
            | Self::ObjectRuntimeType { result, .. }
            | Self::TypeId { result, .. }
            | Self::TypeName { result, .. }
            | Self::TypeParent { result, .. }
            | Self::ListNew { result, .. }
            | Self::ListLength { result, .. }
            | Self::ListContains { result, .. }
            | Self::ListGet { result, .. }
            | Self::ListRemove { result, .. }
            | Self::ListIteratorNew { result, .. }
            | Self::ListIteratorMoveNext { result, .. }
            | Self::ListIteratorCurrent { result, .. }
            | Self::SetNew { result, .. }
            | Self::SetLength { result, .. }
            | Self::SetAdd { result, .. }
            | Self::SetContains { result, .. }
            | Self::SetRemove { result, .. }
            | Self::MapNew { result, .. }
            | Self::MapLength { result, .. }
            | Self::MapGet { result, .. }
            | Self::MapContainsKey { result, .. }
            | Self::MapRemove { result, .. }
            | Self::MapKeys { result, .. }
            | Self::MapValues { result, .. }
            | Self::SetToList { result, .. }
            | Self::ListDir { result, .. }
            | Self::Argv { result, .. }
            | Self::ObjectNew { result, .. }
            | Self::FieldGet { result, .. }
            | Self::Load { result, .. }
            | Self::StaticLoad { result, .. }
            | Self::IntToDouble { result, .. }
            | Self::IntToChar { result, .. }
            | Self::CharToInt { result, .. }
            | Self::BoxValue { result, .. }
            | Self::NullAssert { result, .. }
            | Self::TypeAssert { result, .. }
            | Self::Unary { result, .. }
            | Self::Binary { result, .. }
            | Self::CheckedIntDivide { result, .. }
            | Self::CheckedIntRemainder { result, .. }
            | Self::Phi { result, .. }
            | Self::AtomicIntNew { result, .. }
            | Self::AtomicIntLoad { result, .. }
            | Self::AtomicIntAdd { result, .. }
            | Self::AtomicIntCompareAndSwap { result, .. }
            | Self::ArrayAllocate { result, .. }
            | Self::ArrayFromBuffer { result, .. }
            | Self::ArrayGetFlat { result, .. }
            | Self::ArrayAdd { result, .. }
            | Self::ArraySub { result, .. }
            | Self::ArrayMul { result, .. }
            | Self::ArrayDiv { result, .. }
            | Self::ArraySum { result, .. }
            | Self::ArrayMax { result, .. }
            | Self::ArrayMin { result, .. }
            | Self::ArrayMatmul { result, .. }
            | Self::ArraySolve { result, .. }
            | Self::ArrayFastMatmul { result, .. }
            | Self::ArrayParallelMap { result, .. }
            | Self::ArrayDot { result, .. }
            | Self::ArrayConvolve { result, .. }
            | Self::ArraySquaredDeviations { result, .. }
            | Self::ArrayTranspose { result, .. }
            | Self::ArrayFill { result, .. }
            | Self::ArrayIota { result, .. }
            | Self::ArrayCopy { result, .. }
            | Self::ArrayParallelReduce { result, .. }
            | Self::ArrayView { result, .. }
            | Self::ArraySize { result, .. }
            | Self::ArrayNdim { result, .. }
            | Self::ArrayDtype { result, .. }
            | Self::ArrayShape { result, .. } => Some(*result),
            Self::Call { result, .. }
            | Self::CallIndirect { result, .. }
            | Self::VirtualCall { result, .. }
            | Self::StdCall { result, .. } => *result,
            Self::ExceptionSet { .. }
            | Self::GeneratorSetSlot { .. }
            | Self::StreamSetSlot { .. }
            | Self::StreamCancel { .. }
            | Self::AsyncSetSlot { .. }
            | Self::AsyncSchedule { .. }
            | Self::GeneratorClose { .. }
            | Self::FieldSet { .. }
            | Self::Store { .. }
            | Self::StaticStore { .. }
            | Self::ListAdd { .. }
            | Self::ListSet { .. }
            | Self::MapSet { .. }
            | Self::StdWrite { .. }
            | Self::FileWriteText { .. }
            | Self::FileDelete { .. }
            | Self::FileCopy { .. }
            | Self::FileRename { .. }
            | Self::FileHandleWrite { .. }
            | Self::FileHandleWriteBytes { .. }
            | Self::FileHandleFlush { .. }
            | Self::FileHandleClose { .. }
            | Self::FileHandleTruncate { .. }
            | Self::ParallelSignal { .. }
            | Self::ParallelRun { .. }
            | Self::ParallelForRun { .. }
            | Self::AtomicIntStore { .. }
            | Self::ArraySetFlat { .. } => None,
        }
    }

    /// Visit uses only. A phi consumes each operand on its incoming edge,
    /// which is handled separately by the caller.
    pub(crate) fn visit_inputs_mut(&mut self, mut visit: impl FnMut(&mut ValueId)) {
        use Instruction::*;
        match self {
            ConstInt { .. }
            | ConstDouble { .. }
            | ConstBool { .. }
            | ConstChar { .. }
            | ConstString { .. }
            | ConstNull { .. }
            | ConstFunction { .. }
            | ExceptionHas { .. }
            | ExceptionTake { .. }
            | GeneratorNew { .. }
            | AsyncFutureNew { .. }
            | StreamNew { .. }
            | ListNew { .. }
            | SetNew { .. }
            | MapNew { .. }
            | Argv { .. }
            | ObjectNew { .. }
            | Load { .. }
            | ParallelSignal { .. }
            | StaticLoad { .. } => {}
            ExceptionSet { value, .. }
            | ExceptionMatches { value, .. }
            | CellNew { value, .. }
            | StdWrite { value, .. }
            | Store { value, .. }
            | StaticStore { value, .. } => {
                visit(value);
            }
            CellGet { cell, .. } => {
                visit(cell);
            }
            CellSet { cell, value, .. } => {
                visit(cell);
                visit(value);
            }
            ClosureNew { captures, .. } => {
                for value in captures {
                    visit(value);
                }
            }
            ClosureCaptureGet { closure, .. } => {
                visit(closure);
            }
            StringConcat { left, right, .. }
            | Binary { left, right, .. }
            | CheckedIntDivide { left, right, .. }
            | CheckedIntRemainder { left, right, .. }
            | ArrayAdd { left, right, .. }
            | ArraySub { left, right, .. }
            | ArrayMul { left, right, .. }
            | ArrayDiv { left, right, .. }
            | ArrayMatmul { left, right, .. }
            | ArrayFastMatmul { left, right, .. }
            | ArraySolve { left, right, .. }
            | ArrayDot { left, right, .. } => {
                visit(left);
                visit(right);
            }
            StringLength { object, .. }
            | ListLength { object, .. }
            | SetLength { object, .. }
            | MapLength { object, .. }
            | MapKeys { object, .. }
            | MapValues { object, .. }
            | SetToList { object, .. }
            | ObjectHash { object, .. }
            | ObjectRuntimeType { object, .. }
            | TypeId { object, .. }
            | TypeName { object, .. }
            | TypeParent { object, .. }
            | FieldGet { object, .. }
            | AtomicIntLoad { object, .. } => {
                visit(object);
            }
            StringCodePointAt { object, index, .. } | ListGet { object, index, .. } => {
                visit(object);
                visit(index);
            }
            StringSubstring {
                object, start, end, ..
            } => {
                visit(object);
                visit(start);
                visit(end);
            }
            StringContains { object, needle, .. } => {
                visit(object);
                visit(needle);
            }
            StringStartsWith { object, prefix, .. } => {
                visit(object);
                visit(prefix);
            }
            StringEndsWith { object, suffix, .. } => {
                visit(object);
                visit(suffix);
            }
            StringIteratorNew { string, .. } => {
                visit(string);
            }
            StringIteratorMoveNext { iterator, .. }
            | StringIteratorCurrent { iterator, .. }
            | ListIteratorMoveNext { iterator, .. }
            | ListIteratorCurrent { iterator, .. } => {
                visit(iterator);
            }
            GeneratorSetSlot {
                generator, value, ..
            } => {
                visit(generator);
                visit(value);
            }
            AsyncSetSlot { future, value, .. } => {
                visit(future);
                visit(value);
            }
            AsyncSchedule { future, .. } => {
                visit(future);
            }
            AsyncAwaitedValue { owner, .. } => {
                visit(owner);
            }
            StreamSetSlot { stream, value, .. } => {
                visit(stream);
                visit(value);
            }
            StreamRequestNext { stream, .. }
            | StreamCurrent { stream, .. }
            | StreamCancel { stream, .. } => {
                visit(stream);
            }
            GeneratorMoveNext { generator, .. }
            | GeneratorCurrent { generator, .. }
            | GeneratorClose { generator, .. } => {
                visit(generator);
            }
            ListAdd { object, value, .. }
            | ListContains { object, value, .. }
            | ListRemove { object, value, .. }
            | SetAdd { object, value, .. }
            | SetContains { object, value, .. }
            | SetRemove { object, value, .. }
            | FieldSet { object, value, .. }
            | AtomicIntStore { object, value, .. } => {
                visit(object);
                visit(value);
            }
            ListSet {
                object,
                index,
                value,
                ..
            } => {
                visit(object);
                visit(index);
                visit(value);
            }
            ListIteratorNew { list, .. } => {
                visit(list);
            }
            MapGet { object, key, .. }
            | MapContainsKey { object, key, .. }
            | MapRemove { object, key, .. } => {
                visit(object);
                visit(key);
            }
            MapSet {
                object, key, value, ..
            } => {
                visit(object);
                visit(key);
                visit(value);
            }
            ListDir { path, .. }
            | FileExists { path, .. }
            | FileLength { path, .. }
            | FileLastModified { path, .. }
            | FileReadText { path, .. }
            | FileDelete { path, .. } => {
                visit(path);
            }
            StdCall { arguments, .. } | Call { arguments, .. } => {
                for value in arguments {
                    visit(value);
                }
            }
            FileCopy {
                path, destination, ..
            }
            | FileRename {
                path, destination, ..
            } => {
                visit(path);
                visit(destination);
            }
            FileWriteText { path, value, .. } => {
                visit(path);
                visit(value);
            }
            FutureDelayed { microseconds, .. } => {
                visit(microseconds);
            }
            HttpGet { url, .. } | HttpGetResponse { url, .. } => {
                visit(url);
            }
            HttpPost {
                url,
                body,
                content_type,
                ..
            } => {
                visit(url);
                visit(body);
                visit(content_type);
            }
            HttpResponseStatus { response, .. } | HttpResponseBody { response, .. } => {
                visit(response);
            }
            HttpResponseHeader { response, name, .. } => {
                visit(response);
                visit(name);
            }
            FileOpen {
                path,
                mode,
                content_type,
                encoding,
                ..
            } => {
                visit(path);
                visit(mode);
                visit(content_type);
                visit(encoding);
            }
            FileHandleRead { handle, .. }
            | FileHandleReadLine { handle, .. }
            | FileHandleReadLines { handle, .. }
            | FileHandleFlush { handle, .. }
            | FileHandleClose { handle, .. }
            | FileHandleState { handle, .. }
            | FileHandleTell { handle, .. } => {
                visit(handle);
            }
            FileHandleReadBytes { handle, count, .. } => {
                visit(handle);
                visit(count);
            }
            FileHandleWriteBytes { handle, bytes, .. } => {
                visit(handle);
                visit(bytes);
            }
            FileHandleWrite { handle, value, .. } => {
                visit(handle);
                visit(value);
            }
            FileHandleSeek {
                handle,
                offset,
                origin,
                ..
            } => {
                visit(handle);
                visit(offset);
                visit(origin);
            }
            FileHandleTruncate { handle, length, .. } => {
                visit(handle);
                visit(length);
            }
            IntToDouble { operand, .. }
            | IntToChar { operand, .. }
            | CharToInt { operand, .. }
            | BoxValue { operand, .. }
            | NullAssert { operand, .. }
            | TypeAssert { operand, .. }
            | Unary { operand, .. } => {
                visit(operand);
            }
            ParallelForRun { start, end, closure, .. } => {
                visit(start);
                visit(end);
                if let Some(env) = closure {
                    visit(env);
                }
            }
            VirtualCall {
                object, arguments, ..
            } => {
                visit(object);
                for value in arguments {
                    visit(value);
                }
            }
            CallIndirect {
                callee, arguments, ..
            } => {
                visit(callee);
                for value in arguments {
                    visit(value);
                }
            }
            AtomicIntNew { initial, .. } => {
                visit(initial);
            }
            AtomicIntAdd { object, delta, .. } => {
                visit(object);
                visit(delta);
            }
            AtomicIntCompareAndSwap {
                object,
                expected,
                desired,
                ..
            } => {
                visit(object);
                visit(expected);
                visit(desired);
            }
            ArrayAllocate { shape, .. } => {
                visit(shape);
            }
            ArrayFromBuffer { data, shape, .. } => {
                visit(data);
                visit(shape);
            }
            ArrayGetFlat { array, index, .. } => {
                visit(array);
                visit(index);
            }
            ArraySetFlat {
                array,
                index,
                value,
                ..
            } => {
                visit(array);
                visit(index);
                visit(value);
            }
            ArraySum { array, .. }
            | ArrayMax { array, .. }
            | ArrayMin { array, .. }
            | ArrayTranspose { array, .. }
            | ArrayCopy { array, .. }
            | ArraySize { array, .. }
            | ArrayNdim { array, .. }
            | ArrayDtype { array, .. }
            | ArrayShape { array, .. } => {
                visit(array);
            }
            ArrayParallelMap { array, closure, .. } => {
                visit(array);
                visit(closure);
            }
            ArrayConvolve { array, kernel, mode, .. } => {
                visit(array);
                visit(kernel);
                visit(mode);
            }
            ArraySquaredDeviations { array, mean, .. } => {
                visit(array);
                visit(mean);
            }
            ArrayFill { array, value, .. } => {
                visit(array);
                visit(value);
            }
            ArrayIota {
                array, start, step, ..
            } => {
                visit(array);
                visit(start);
                visit(step);
            }
            ArrayParallelReduce {
                array,
                closure,
                initial,
                ..
            } => {
                visit(array);
                visit(closure);
                visit(initial);
            }
            ArrayView {
                array,
                new_shape,
                strides,
                offset,
                ..
            } => {
                visit(array);
                visit(new_shape);
                visit(strides);
                visit(offset);
            }
            ParallelRun { tasks, .. } => {
                for task in tasks {
                    if let Some(closure) = &mut task.closure {
                        visit(closure);
                    }
                }
            }
            Phi { .. } => {}
        }
    }
}

impl Terminator {
    pub(crate) fn visit_inputs_mut(&mut self, mut visit: impl FnMut(&mut ValueId)) {
        use Terminator::*;
        match self {
            Return(value) => {
                if let Some(value) = value {
                    visit(value);
                }
            }
            GeneratorYield { value, .. } => visit(value),
            AsyncSuspend { owner, awaited, .. } | StreamSuspend { owner, awaited, .. } => {
                visit(owner);
                visit(awaited);
            }
            AsyncComplete { owner, value, .. } => {
                visit(owner);
                if let Some(value) = value {
                    visit(value);
                }
            }
            AsyncFail { owner, error } | StreamFail { owner, error } => {
                visit(owner);
                visit(error);
            }
            StreamYield { owner, value, .. } => {
                visit(owner);
                visit(value);
            }
            StreamComplete { owner } => visit(owner),
            Branch { condition, .. } => visit(condition),
            Jump(_) | GeneratorComplete | ExceptionReturn | Unreachable => {}
        }
    }
}
