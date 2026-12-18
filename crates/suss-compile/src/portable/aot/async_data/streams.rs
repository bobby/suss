//! Lower the canonical stream copy ABI to ordinary private result layouts.
//! The reader moves once into the frame and then either to the next chunk
//! or to canonical drop. Unclaimed results use the existing owner lease.
use super::*;
use Instruction::*;

pub(super) const LIMIT: u32 = 16;
const WORD: MemArg = MemArg {
    offset: 0,
    align: 2,
    memory_index: 0,
};

impl Plan<'_> {
    pub(super) fn reading_stream(&self) -> bool {
        self.transfer.is_some_and(|op| op.stream && !op.writer)
    }

    pub(super) fn stream_reader_source(&self, records: super::super::RecordNames<'_>) -> Result<String, Diagnostic> {
        self.registry.source_with(
            records,
            &include_str!("stream_reader.sus").replace("__LIMIT__", &LIMIT.to_string()),
        )
    }

    pub(crate) fn configure_transfer(
        &mut self,
        op: super::super::endpoints::Transfer,
    ) -> Result<(), Diagnostic> {
        self.transfer = Some(op);
        if self.reading_stream() {
            // The chunk and its optional continuation are private codec
            // nodes. Only the stream elements are declared by the world.
            let chunk = self.import_result.unwrap();
            let composite::Shape::Product { fields, .. } = &self.registry.nodes[chunk].shape else {
                unreachable!("stream reader result is a pair")
            };
            let continuation = fields[1].2;
            self.registry.nodes[chunk].declaration = None;
            self.registry.nodes[continuation].declaration = None;
            let (stride, align) = self.stream_element();
            let frame = self.import_frame.as_mut().unwrap();
            frame.align = frame.align.max(align);
            frame.size = aligned(frame.size, align)?
                .checked_add(
                    stride
                        .checked_mul(LIMIT)
                        .ok_or_else(|| error("Stream chunk exceeds memory32"))?,
                )
                .ok_or_else(|| error("Stream read frame exceeds memory32"))?;
        }
        Ok(())
    }

    pub(super) fn stream_element(&self) -> (u32, u32) {
        let Some(ty) = self.transfer.unwrap().payload(self.registry.resolve) else {
            return (0, 1);
        };
        let item = &self.registry.nodes[self.registry.index(ty)];
        (item.size, item.align)
    }

    pub(super) fn start_read(&self, code: &mut CodeSection) {
        let frame = self.import_frame.as_ref().unwrap();
        let mut f = Function::new([]);
        emit(&mut f, &[LocalGet(0), I32Load(WORD)]);
        pointer(&mut f, 0, frame.size - self.stream_element().0 * LIMIT);
        pointer(&mut f, 0, frame.parameters.offset(1));
        emit(&mut f, &[I32Load(WORD), Call(HOST), End]);
        code.function(&f);
    }

    pub(super) fn read_receipt(
        &self,
        types: &mut TypeSection,
        functions: &mut FunctionSection,
        code: &mut CodeSection,
        exports: &mut ExportSection,
        first: u32,
        shared: &resources::Shared,
    ) {
        exports.export("stream-receipt", ExportKind::Func, first + functions.len());
        functions.function(signature(types, vec![ValType::I32; 2], vec![ValType::I32]));
        let (stride, align) = self.stream_element();
        let frame = self.import_frame.as_ref().unwrap();
        let mut f = Function::new([(4, ValType::I32)]);
        // Params frame, packed receipt. Locals count, status, bytes, list.
        emit(
            &mut f,
            &[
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
                LocalTee(3),
                I32Const(2),
                I32GtU,
                LocalGet(1),
                I32Const(4),
                I32ShrU,
                LocalTee(2),
            ],
        );
        pointer(&mut f, 0, frame.parameters.offset(1));
        emit(
            &mut f,
            &[
                I32Load(WORD),
                I32GtU,
                I32Or,
                If(BlockType::Empty),
                Unreachable,
                End,
            ],
        );
        // Copy exactly the acknowledged prefix. The list deallocator sees
        // the actual allocation size even on a short read or cancellation.
        let mut next = frame.result_offset;
        if stride != 0 {
            emit(
                &mut f,
                &[
                    LocalGet(2),
                    I32Const(stride as i32),
                    I32Mul,
                    LocalTee(4),
                    If(BlockType::Empty),
                    I32Const(0),
                    I32Const(0),
                    I32Const(align as i32),
                    LocalGet(4),
                    Call(HELPERS + 2),
                    LocalTee(5),
                ],
            );
            pointer(&mut f, 0, frame.size - stride * LIMIT);
            emit(
                &mut f,
                &[
                    LocalGet(4),
                    MemoryCopy {
                        src_mem: 0,
                        dst_mem: 0,
                    },
                    End,
                ],
            );
            pointer(&mut f, 0, next);
            emit(&mut f, &[LocalGet(5), I32Store(WORD)]);
            next += 4;
        }
        pointer(&mut f, 0, next);
        emit(&mut f, &[LocalGet(2), I32Store(WORD)]);
        // The synthetic result is tuple<list<T>,option<stream<T>>>.
        // Unit streams use their exact count instead of a byte buffer.
        next += 4;
        pointer(&mut f, 0, next);
        emit(
            &mut f,
            &[
                LocalGet(3),
                I32Eqz,
                I32Store8(MemArg { align: 0, ..WORD }),
                LocalGet(3),
                If(BlockType::Empty),
            ],
        );
        let op = self.transfer.unwrap();
        let ordinal = self
            .resources
            .as_ref()
            .unwrap()
            .owned_ordinal(self.registry.resolve, op.id)
            .unwrap();
        emit(
            &mut f,
            &[
                LocalGet(0),
                I32Load(WORD),
                Call(shared.drop_calls[ordinal as usize]),
                Else,
            ],
        );
        pointer(&mut f, 0, next + 4);
        emit(
            &mut f,
            &[
                LocalGet(0),
                I32Load(WORD),
                I32Store(WORD),
                End,
                // A cancelled operation can still own a prefix. Mark its frame
                // initialized so normal unclaimed-result retirement handles it.
                I32Const(2),
                End,
            ],
        );
        code.function(&f);
    }
}
