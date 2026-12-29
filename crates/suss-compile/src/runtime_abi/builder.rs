//! Construction helpers that preserve Wasm local groups and control depth.
use super::*;

/// A consecutive range of global slots. The next range can start at the
/// previous range's last slot plus its width.
macro_rules! globals {
    ($base:expr; $($(#[$attr:meta])* $vis:vis $name:ident,)+) => {
        #[allow(non_camel_case_types)]
        #[repr(u32)]
        enum GlobalAlloc { $($name,)+ }
        $($(#[$attr])* $vis const $name: u32 = $base + GlobalAlloc::$name as u32;)+
    }
}

pub(super) struct Locals {
    next: u32,
    pub(super) groups: Vec<(u32, ValType)>,
}

impl Locals {
    pub(super) fn new(parameters: &[ValType]) -> Self {
        Self { next: parameters.len() as u32, groups: Vec::new() }
    }

    pub(super) fn alloc(&mut self, ty: ValType) -> u32 {
        let index = self.next;
        self.next += 1;
        if let Some((count, last)) = self.groups.last_mut() && *last == ty {
            *count += 1;
        } else {
            self.groups.push((1, ty));
        }
        index
    }
}

pub(super) trait Code: Sized {
    fn scoped(&mut self, start: Instruction<'static>, emit: impl FnOnce(&mut Self));
    fn if_(&mut self, emit: impl FnOnce(&mut Self)) {
        self.scoped(Instruction::If(BlockType::Empty), emit);
    }
    fn loop_(&mut self, emit: impl FnOnce(&mut Self)) {
        self.scoped(Instruction::Loop(BlockType::Empty), emit);
    }
    fn block(&mut self, emit: impl FnOnce(&mut Self)) {
        self.scoped(Instruction::Block(BlockType::Empty), emit);
    }
}

impl Code for Vec<Instruction<'static>> {
    fn scoped(&mut self, start: Instruction<'static>, emit: impl FnOnce(&mut Self)) {
        self.push(start);
        emit(self);
        self.push(Instruction::End);
    }
}

/// `throw-value`, the one function that holds a `throw`. Wasmtime compiles a
/// `throw` as a call that preserves no register, so a function holding one
/// saves every callee-saved register on each entry (#801). Every other
/// function, in the runtime and in compiled code, calls this one instead,
/// which costs only the throw. It follows the numeric helper's functions.
pub(super) const THROW_FUNCTION: u32 = 29;
pub(super) fn throw_error(body: &mut Vec<Instruction<'static>>, text: &str) {
    throw_described(body, nominal::ERROR_GLOBAL, text);
}
/// Throw an error with the descriptor in this global.
pub(super) fn throw_described(body: &mut Vec<Instruction<'static>>, descriptor: u32, text: &str) {
    use Instruction::*;
    let message: Vec<_> = text.encode_utf16().collect();
    body.push(GlobalGet(descriptor));
    body.extend(message.iter().map(|unit| I32Const(*unit as i32)));
    body.extend([
        ArrayNewFixed {
            array_type_index: STRING,
            array_size: message.len() as u32,
        },
        sentinel_value(NIL),
        sentinel_value(NIL),
        I32Const(0), // Identity UID, unassigned.
        RefI31,
        StructNew(8),
        Call(THROW_FUNCTION), Unreachable,
    ]);
}
