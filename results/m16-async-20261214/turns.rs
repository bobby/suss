use std::collections::BTreeSet;

use suss_compile::{
    portable::{
        self,
        resolve::{Environment, Phase},
    },
    runtime_abi,
};
use wasmtime::{
    Config, Engine, Global, GlobalType, Instance, Linker, Module, Mutability, RefType, Store, Val,
    ValType,
};

struct Harness {
    store: Store<()>,
    counters: Vec<Global>,
    linker: Linker<()>,
    environment: Environment,
    cells: BTreeSet<(String, String)>,
}
fn compile(engine: &Engine, bytes: &[u8]) -> Module {
    if std::env::var_os("COUNT_OPS").is_some() {
        Module::new(engine, counted(bytes)).unwrap()
    } else {
        Module::new(engine, bytes).unwrap()
    }
}
impl Harness {
    fn new() -> Self {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        let engine = Engine::new(&config).unwrap();
        let mut store = Store::new(&engine, ());
        store.set_fuel(20_000_000).unwrap();
        let mut linker = Linker::new(&engine);
        let bytes = runtime_abi::module();
        let runtime = Instance::new(&mut store, &compile(&engine, &bytes), &[]).unwrap();
        linker
            .instance(&mut store, "suss.runtime", runtime)
            .unwrap();
        let bindings = portable::core_bindings::compile(Phase::Runtime).unwrap();
        println!("runtime={} core={}", bytes.len(), bindings.wasm.len());
        let instance = linker
            .instantiate(&mut store, &compile(&engine, &bindings.wasm))
            .unwrap();
        linker
            .instance(&mut store, "suss.bindings.runtime", instance)
            .unwrap();
        let counters = [runtime, instance]
            .into_iter()
            .filter_map(|i| i.get_global(&mut store, "ops"))
            .collect();
        let cells = bindings
            .cells
            .iter()
            .map(|g| (g.import_module().to_owned(), g.import_name()))
            .collect();
        Self {
            store,
            linker,
            cells,
            counters,
            environment: Environment::default(),
        }
    }
    fn function(&mut self, name: &str) -> wasmtime::Func {
        self.linker
            .get(&mut self.store, "suss.bindings.runtime", name)
            .or_else(|_| self.linker.get(&mut self.store, "suss.runtime", name))
            .unwrap()
            .into_func()
            .unwrap()
    }
    fn value(&mut self, name: &str, args: &[Val]) -> Val {
        self.store.set_fuel(1_000_000).unwrap();
        let mut result = [Val::null_any_ref()];
        self.function(name)
            .call(&mut self.store, args, &mut result)
            .unwrap();
        result[0].clone()
    }
    fn integer(&mut self, name: &str, args: &[Val]) -> i32 {
        self.store.set_fuel(1_000_000).unwrap();
        for g in &self.counters {
            g.set(&mut self.store, Val::I64(0)).unwrap();
        }
        let mut result = [Val::I32(-1)];
        self.function(name)
            .call(&mut self.store, args, &mut result)
            .unwrap();
        let cost = if self.counters.is_empty() {
            1_000_000 - self.store.get_fuel().unwrap()
        } else {
            self.counters
                .iter()
                .map(|g| g.get(&mut self.store).unwrap_i64() as u64)
                .sum()
        };
        println!("{name} {cost}");
        result[0].unwrap_i32()
    }
    fn enter(&mut self, key: i32) -> i32 {
        self.integer("async-enter-invocation", &[Val::I32(key)])
    }
    fn run(&mut self, key: i32) -> bool {
        match self.integer("async-run-invocation", &[Val::I32(key)]) {
            0 => false,
            1 => true,
            other => panic!("invalid scheduler result {other}"),
        }
    }
    fn cancel(&mut self, key: i32) -> i32 {
        self.integer("async-cancel-invocation", &[Val::I32(key)])
    }
    fn link_cell(&mut self, identity: &portable::resolve::Global, cell: Val) {
        let ty = cell
            .unwrap_anyref()
            .unwrap()
            .as_struct(&self.store)
            .unwrap()
            .unwrap()
            .ty(&self.store)
            .unwrap();
        let global = Global::new(
            &mut self.store,
            GlobalType::new(
                ValType::Ref(RefType::new(false, ty.into())),
                Mutability::Const,
            ),
            cell,
        )
        .unwrap();
        self.linker
            .define(
                &self.store,
                identity.import_module(),
                &identity.import_name(),
                global,
            )
            .unwrap();
        self.cells
            .insert((identity.import_module().to_owned(), identity.import_name()));
    }
    fn source(&mut self, source: &str) -> Val {
        self.store.set_fuel(1_000_000).unwrap();
        let prepared =
            portable::prepare_fragment(source, &self.environment, Phase::Runtime).unwrap();
        for identity in &prepared.cells {
            let key = (identity.import_module().to_owned(), identity.import_name());
            if !self.cells.contains(&key) {
                let cell = self.value("binding-unbound", &[]);
                self.link_cell(identity, cell);
            }
        }
        let module = compile(self.store.engine(), &prepared.wasm);
        let instance = self.linker.instantiate(&mut self.store, &module).unwrap();
        self.counters
            .extend(instance.get_global(&mut self.store, "ops"));
        let mut result = [Val::null_any_ref()];
        instance
            .get_func(&mut self.store, "eval")
            .unwrap()
            .call(&mut self.store, &[], &mut result)
            .unwrap();
        self.environment = prepared.environment;
        result[0].clone()
    }
}
#[test]
fn profile() {
    let mut h = Harness::new();
    h.source("(def trace 0) (def dependency (suss.internal.async/pending)) (def initializer (suss.async/future* 77))");
    h.enter(-1);
    h.source("(def parent (suss.async/future* (try (suss.async/await* dependency) (finally (set! trace (+ trace 1))))))");
    h.enter(2);
    assert!(h.run(-1));
    h.integer("async-scheduler-pending-task-count", &[]);
    h.integer("async-invocation-retiring-count", &[Val::I32(-1)]);
    let owner = h.source("parent");
    h.integer("async-future-task-owned", &[owner.clone()]);
    h.integer("async-task-cancel-requested", &[owner]);
    h.integer("async-producer-service", &[]);
    assert_eq!(h.cancel(-1), 1);
    assert!(h.run(-1));
    assert!(h.run(0));
    assert!(!h.run(0));

    h.enter(3);
    println!("stream reader, writer and resumed reader");
    h.source("(def pair (suss.internal.async/stream-pair 1))
              (def reader (suss.internal.async/stream-pair-reader pair))
              (def writer (suss.internal.async/stream-pair-writer pair))
              (def chunk (suss.internal.async/stream-chunk-new 1))
              (suss.internal.async/stream-chunk-set chunk 0 17)
              (suss.async/future* (suss.async/await* (suss.internal.async/stream-operation-future
                (suss.internal.async/stream-begin-read reader 1))))
              (suss.async/future* (suss.async/await* (suss.internal.async/stream-operation-future (suss.internal.async/stream-begin-write writer chunk))))");
    assert!(h.run(3));
    assert!(h.run(3));
    h.function("stream-service").call(&mut h.store, &[], &mut []).unwrap();
    assert!(h.run(3));
    assert!(h.run(3));

    h.enter(4);
    println!("loop yield and resume");
    h.source("(suss.async/future* (loop [n 0] (if (< n 3) (recur (+ n 1)) n)))");
    assert!(h.run(4));
    assert!(h.run(4));
}
// Append an independent mutable counter to every module. Charge one per
// executed operator except structured delimiters. Both measurements count
// the runtime, core and prepared fragments. No counter op counts itself.
fn counted(bytes: &[u8]) -> Vec<u8> {
    use wasm_encoder::{Encode, Instruction};
    use wasmparser::{Operator, Parser, Payload};
    fn section(out: &mut Vec<u8>, id: u8, section: &Vec<u8>) {
        out.push(id);
        (section.len() as u32).encode(out);
        out.extend_from_slice(section);
    }
    let mut out = bytes[..8].to_vec();
    let mut global = 0u32;
    let mut declared = false;
    let mut code = Vec::new();
    for p in Parser::new(0).parse_all(bytes) {
        let p = p.unwrap();
        match &p {
            Payload::ImportSection(r) => {
                for i in r.clone().into_imports() {
                    if matches!(i.unwrap().ty, wasmparser::TypeRef::Global(_)) {
                        global += 1
                    }
                }
            }
            Payload::GlobalSection(r) => {
                declared = true;
                global += r.count();
                let mut b = vec![];
                (r.count() + 1).encode(&mut b);

                let mut n = Vec::new();
                r.count().encode(&mut n);
                b.extend_from_slice(
                    &bytes[r.range().start as usize..r.range().end as usize][n.len()..],
                );
                b.extend([0x7e, 1, 0x42, 0, 0x0b]);
                section(&mut out, 6, &b);
                continue;
            }
            Payload::ExportSection(r) => {
                if !declared {
                    section(&mut out, 6, &vec![1, 0x7e, 1, 0x42, 0, 0x0b]);
                }
                let mut b = vec![];
                (r.count() + 1).encode(&mut b);
                let mut n = Vec::new();
                r.count().encode(&mut n);
                b.extend_from_slice(
                    &bytes[r.range().start as usize..r.range().end as usize][n.len()..],
                );
                "ops".encode(&mut b);
                b.push(3);
                global.encode(&mut b);
                section(&mut out, 7, &b);
                continue;
            }
            Payload::CodeSectionStart { count, .. } => {
                count.encode(&mut code);
                continue;
            }
            Payload::CodeSectionEntry(body) => {
                let mut ops = body.get_operators_reader().unwrap();
                let mut b =
                    bytes[body.range().start as usize..ops.original_position() as usize].to_vec();
                let mut n = 0;
                let mut start = ops.original_position();
                while !ops.eof() {
                    let op = ops.read().unwrap();
                    if !matches!(op, Operator::Else | Operator::End) {
                        n += 1;
                    }
                    if matches!(
                        op,
                        Operator::Loop { .. }
                            | Operator::If { .. }
                            | Operator::Else
                            | Operator::End
                            | Operator::Br { .. }
                            | Operator::BrIf { .. }
                            | Operator::BrTable { .. }
                            | Operator::BrOnNull { .. }
                            | Operator::BrOnNonNull { .. }
                            | Operator::BrOnCast { .. }
                            | Operator::BrOnCastFail { .. }
                            | Operator::Return
                            | Operator::ReturnCall { .. }
                            | Operator::ReturnCallRef { .. }
                            | Operator::Throw { .. }
                            | Operator::ThrowRef
                            | Operator::Unreachable
                            | Operator::Call { .. }
                            | Operator::CallRef { .. }
                            | Operator::CallIndirect { .. }
                    ) {
                        if n != 0 {
                            for i in [
                                Instruction::GlobalGet(global),
                                Instruction::I64Const(n),
                                Instruction::I64Add,
                                Instruction::GlobalSet(global),
                            ] {
                                i.encode(&mut b);
                            }
                        }
                        b.extend_from_slice(
                            &bytes[start as usize..ops.original_position() as usize],
                        );
                        start = ops.original_position();
                        n = 0;
                    }
                }
                (b.len() as u32).encode(&mut code);
                code.extend(b);
                continue;
            }
            _ => {}
        }
        if !code.is_empty() {
            section(&mut out, 10, &code);
            code.clear();
        }
        if let Some((id, range)) = p.as_section() {
            section(
                &mut out,
                id,
                &bytes[range.start as usize..range.end as usize].to_vec(),
            );
        }
    }
    out
}
