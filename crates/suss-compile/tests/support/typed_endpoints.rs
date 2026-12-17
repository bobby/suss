//! Private aliases for the generated component's existing counters. Original
//! bytes are a prefix of the observed component. No core code is replaced.
use crate::{portable_aot_wit_future_readers::canonical_stats, typed_wit::drive};
use wasmtime::{
    Store,
    component::{Instance, TypedFunc},
};
#[path = "async_ownership_stats.rs"]
mod journals;
#[path = "async_owned_result_stats.rs"]
mod leases;
#[path = "standalone_owned_wake_stats.rs"]
mod wake;

pub fn instrument(original: &[u8]) -> Vec<u8> {
    let bytes = wake::instrument(&leases::instrument(&journals::instrument(
        &canonical_stats::instrument(original),
    )));
    assert!(bytes.starts_with(original));
    bytes
}

pub struct Counters {
    memory: TypedFunc<(), (u64,)>,
    journals: TypedFunc<(), (u64,)>,
    leases: TypedFunc<(), (u64,)>,
    roots: Vec<TypedFunc<(), (u32,)>>,
}
impl Counters {
    pub fn get<T: 'static>(
        store: &mut Store<T>,
        instance: Instance,
        drivers: usize,
    ) -> wasmtime::Result<Self> {
        Self::in_view(store, instance, drivers, "caller-view")
    }
    pub fn in_view<T: 'static>(
        store: &mut Store<T>,
        instance: Instance,
        drivers: usize,
        name: &str,
    ) -> wasmtime::Result<Self> {
        let view = instance.get_export_index(&mut *store, None, name);
        let mut lookup = |name: &str| {
            instance
                .get_export_index(&mut *store, view.as_ref(), name)
                .ok_or_else(|| wasmtime::Error::msg(format!("missing {name}")))
        };
        let memory = lookup("canonical-stats")?;
        let journals = lookup("async-ownership-stats")?;
        let leases = lookup("owned-result-stats")?;
        let mut names = vec![lookup("wake-stats")?];
        for i in 0..drivers {
            let name = if i == 0 {
                "async-retirement-stats".to_owned()
            } else {
                format!("async-retirement-stats-{i}")
            };
            names.push(lookup(&name)?);
        }
        let roots = names
            .into_iter()
            .map(|index| instance.get_typed_func(&mut *store, index))
            .collect::<wasmtime::Result<_>>()?;
        Ok(Self {
            memory: instance.get_typed_func(&mut *store, memory)?,
            journals: instance.get_typed_func(&mut *store, journals)?,
            leases: instance.get_typed_func(&mut *store, leases)?,
            roots,
        })
    }
    pub fn retired<T: Send + 'static>(
        &self,
        store: &mut Store<T>,
        journal_count: u64,
        lease_bound: u64,
    ) -> wasmtime::Result<()> {
        let (memory,) = drive(self.memory.call_async(&mut *store, ()))?;
        wasmtime::ensure!(memory == 0, "transfer memory still live: {memory}");
        let (ops,) = drive(self.journals.call_async(&mut *store, ()))?;
        wasmtime::ensure!(
            ops == (journal_count * 64) << 32,
            "live operations or unexpected journal capacity: {ops:#x}"
        );
        let (leases,) = drive(self.leases.call_async(&mut *store, ()))?;
        wasmtime::ensure!(
            leases as u32 == 0 && leases >> 32 <= lease_bound,
            "unretired results: {leases:#x}"
        );
        for root in &self.roots {
            wasmtime::ensure!(
                drive(root.call_async(&mut *store, ()))? == (0,),
                "wake or driver still active"
            );
        }
        Ok(())
    }
}

pub fn scopes() -> u32 {
    let scopes =
        std::env::var("SUSS_TYPED_FUTURE_SCOPES").map_or(10_000, |s| s.parse::<u32>().unwrap());
    assert!(scopes > 0);
    scopes
}
pub fn save(name: &str, bytes: &[u8]) {
    use sha2::{Digest, Sha256};
    println!(
        "typed-endpoint artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
    if let Some(dir) = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), bytes).unwrap();
    }
}
pub fn variants(
    name: &str,
    source: &str,
    wit: &str,
    exports: &[&str],
    imports: &[&str],
) -> [(bool, Vec<u8>); 2] {
    world_variants(name, source, wit, "api", exports, imports)
}

pub fn world_variants(
    name: &str,
    source: &str,
    wit: &str,
    world: &str,
    exports: &[&str],
    imports: &[&str],
) -> [(bool, Vec<u8>); 2] {
    use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
    use suss_reader::Symbol;
    println!(
        "typed-endpoint profile={name} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let tmp = tempfile::tempdir().unwrap();
    let input = |ext: &str, text: &str| {
        let path = tmp.path().join(format!("{name}.{ext}"));
        std::fs::write(&path, text).unwrap();
        save(&format!("{name}.{ext}"), text.as_bytes());
        path
    };
    let original = compile_file_with_options(
        &input("sus", source),
        &input("wit", wit),
        Some(world),
        &[],
        &AotOptions {
            exports: exports
                .iter()
                .map(|&n| {
                    (
                        n.to_owned(),
                        Symbol::namespaced("app", n.rsplit('#').next().unwrap()),
                    )
                })
                .collect(),
            async_imports: imports
                .iter()
                .map(|&n| AsyncImportMapping {
                    wit_name: n.into(),
                    source: Symbol::namespaced("host", n),
                })
                .collect(),
            ..Default::default()
        },
    )
    .unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut observed = instrument(&original);
    if wit.contains("error-context") {
        observed = crate::portable_aot_wit_error_context::source_runtime::observe(&observed);
    }
    save(&format!("{name}-false.wasm"), &original);
    save(&format!("{name}-true.wasm"), &observed);
    [(false, original), (true, observed)]
}
