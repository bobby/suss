//! Stream write buffers stay in the journal until a terminal acknowledgment.
//! Advance in canonical element units, including when the element has no bytes.
use super::*;
use Instruction::*;
const WORD: MemArg = MemArg {
    offset: 0,
    align: 2,
    memory_index: 0,
};
/// Maximum items in a single `suss.wit.stream/write` call: matches the
/// canonical ABI 28-bit receipt count (`2^28 - 1`) and fits in `i31ref`.
/// Larger payloads stream automatically across backpressure chunks (#772).
const WRITE_LIMIT: u32 = 0x0FFF_FFFF;

impl Plan<'_> {
    pub(super) fn writing_stream(&self) -> bool {
        self.transfer.is_some_and(|op| op.stream && op.writer)
    }
    pub(super) fn stream_writer_source(&self) -> String {
        let unit = self.stream_element().0 == 0;
        let project = if unit {
            "values".into()
        } else {
            format!("(p{} values)", self.import_params[1])
        };
        include_str!("stream_writer.sus")
            .replace("__COUNT__", if unit { "values" } else { "(count values)" })
            .replace("__PROJECT__", &project)
            .replace("__LIMIT__", &WRITE_LIMIT.to_string())
    }

    fn chunk_count(&self, f: &mut Function) {
        let list = self.import_frame.as_ref().unwrap().parameters.offset(1);
        pointer(
            f,
            0,
            list + if self.stream_element().0 == 0 { 0 } else { 4 },
        );
        f.instruction(&I32Load(WORD));
    }

    fn chunk_ptr(&self, f: &mut Function, index: Option<u32>) {
        let stride = self.stream_element().0;
        if stride == 0 {
            f.instruction(&I32Const(0));
            return;
        }
        pointer(
            f,
            0,
            self.import_frame.as_ref().unwrap().parameters.offset(1),
        );
        f.instruction(&I32Load(WORD));
        if let Some(index) = index {
            emit(
                f,
                &[LocalGet(index), I32Const(stride as i32), I32Mul, I32Add],
            );
        }
    }

    // The handle is on the stack. An empty chunk only publishes EOF.
    pub(super) fn first_chunk(&self, f: &mut Function) {
        self.chunk_count(f);
        emit(f, &[I32Eqz, If(BlockType::Empty), I32Const(0), Return, End]);
        self.chunk_ptr(f, None);
        self.chunk_count(f);
        emit(f, &[Call(HOST), End]);
    }

    pub(super) fn release_chunk(&self, f: &mut Function, cleanup: u32) {
        let chunk = &self.registry.nodes[self.import_params[1]];
        let composite::Shape::List { element, .. } = chunk.shape else {
            return;
        };
        if !self.registry.contains_owned(element) {
            return;
        }
        // Ownership of the accepted prefix has already transferred. The
        // regular list codec frees nested allocations for the entire list.
        pointer(
            f,
            0,
            self.import_frame.as_ref().unwrap().copied_offset.unwrap(),
        );
        emit(
            f,
            &[
                I32Load(WORD),
                LocalSet(2),
                Block(BlockType::Empty),
                Loop(BlockType::Empty),
                LocalGet(2),
            ],
        );
        self.chunk_count(f);
        emit(f, &[I32GeU, BrIf(1)]);
        self.chunk_ptr(f, Some(2));
        emit(
            f,
            &[
                Call(cleanup + element as u32),
                LocalGet(2),
                I32Const(1),
                I32Add,
                LocalSet(2),
                Br(0),
                End,
                End,
            ],
        );
    }

    pub(super) fn write_receipt(
        &self,
        types: &mut TypeSection,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        exports: &mut ExportSection,
        first: u32,
    ) {
        let cursor = self.import_frame.as_ref().unwrap().copied_offset.unwrap();
        exports.export("stream-receipt", ExportKind::Func, first + functions.len());
        functions.function(signature(types, vec![ValType::I32; 3], vec![ValType::I32]));
        // Params frame, packed receipt, may continue. Locals total, cursor,
        // status. A cancellation receipt may include an accepted prefix.
        let mut f = Function::new([(3, ValType::I32)]);
        self.chunk_count(&mut f);
        emit(&mut f, &[LocalSet(3)]);
        pointer(&mut f, 0, cursor);
        emit(
            &mut f,
            &[
                I32Load(WORD),
                LocalSet(4),
                Loop(BlockType::Empty),
                LocalGet(1),
                I32Const(-1),
                I32Eq,
                If(BlockType::Empty),
                I32Const(-1),
                Return,
                End,
                LocalGet(1),
                I32Const(15),
                I32And,
                LocalTee(5),
                I32Const(2),
                I32GtU,
                LocalGet(1),
                I32Const(4),
                I32ShrU,
                LocalGet(4),
                I32Add,
                LocalTee(4),
                LocalGet(3),
                I32GtU,
                I32Or,
                If(BlockType::Empty),
                Unreachable,
                End,
            ],
        );
        pointer(&mut f, 0, cursor);
        emit(
            &mut f,
            &[
                LocalGet(4),
                I32Store(WORD),
                LocalGet(5),
                LocalGet(2),
                I32Eqz,
                I32Or,
                LocalGet(4),
                LocalGet(3),
                I32Eq,
                I32Or,
                If(BlockType::Empty),
                LocalGet(5),
                I32Const(2),
                I32Add,
                Return,
                End,
                LocalGet(0),
                I32Load(WORD),
            ],
        );
        self.chunk_ptr(&mut f, Some(4));
        emit(
            &mut f,
            &[
                LocalGet(3),
                LocalGet(4),
                I32Sub,
                Call(HOST),
                LocalSet(1),
                Br(0),
                End,
                Unreachable,
                End,
            ],
        );
        code.function(&f);
        exports.export("write-outcome", ExportKind::Func, first + functions.len());
        functions.function(signature(types, vec![ValType::I32; 2], vec![VALUE]));
        let mut f = Function::new([]);
        emit(
            &mut f,
            &[
                GlobalGet(ROOT),
                I32Const((self.registry.nodes.len() * 2 + 3) as i32),
                RefI31,
                Call(HELPERS + 6),
                LocalGet(1),
                I32Const(2),
                I32Sub,
                RefI31,
            ],
        );
        pointer(&mut f, 0, cursor);
        emit(
            &mut f,
            &[
                I32Load(WORD),
                RefI31,
                ArrayNewFixed {
                    array_type_index: runtime_abi::ARGS,
                    array_size: 2,
                },
                Call(2),
                End,
            ],
        );
        code.function(&f);
    }
}
