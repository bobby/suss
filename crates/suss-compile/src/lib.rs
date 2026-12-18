//! Suss compiler
//!
//! Compiles Suss source to WebAssembly GC expression bundles and components
//! for user-selected WIT worlds. Every entry point uses the compiled
//! Macro/Runtime pipeline: `suss_reader::forms` reads source, macros run as
//! compiled Wasm in an isolated Macro phase, and `portable` analyzes, lowers
//! and emits Runtime fragments that link against the shared GC runtime
//! (`runtime_abi`) and the shipped core bootstrap.
//!
//! Values follow Clojure: longs, doubles, BigInts, ratios and BigDecimals;
//! strings are UTF-16; collections are persistent GC structures.
//!
//! Compilation runs macros, so it needs the native Wasmtime host
//! (`cfg(suss_host)`). Built for a wasm target, the expression entry points
//! are absent and the component entry points return `CompileError::Unsupported`.
//!
//! # Example
//!
//! ```ignore
//! use suss_compile::Compiler;
//!
//! let source = r#"
//!     (defn ^:export greet [name]
//!       (str "Hello, " name "!"))
//! "#;
//!
//! let wit = r#"
//!     package example:hello;
//!     world hello {
//!         export greet: func(name: string) -> string;
//!     }
//! "#;
//!
//! let mut compiler = Compiler::new();
//! let wasm = compiler.compile(source, wit)?;
//! ```

/// The digest of the compiler sources this build embeds (build_identity.rs),
/// which generated bootstrap artifacts record.
pub fn compiler_source_sha256() -> &'static str {
    env!("SUSS_COMPILER_SOURCE_SHA256")
}
pub mod build_cache;
mod config;
mod error;
pub mod portable;
pub mod runtime_abi;
pub mod worlds;

// Preserve the public paths used by embedders.
#[cfg(suss_host)]
pub use portable::session::analyze as portable_analyze;
#[cfg(suss_host)]
pub use portable::aot::driver as portable_aot;
#[cfg(suss_host)]
pub(crate) use portable::macros::upstream::defn as portable_defn;
pub(crate) use portable::macros::upstream::lazy_seq as portable_lazy_seq;
pub(crate) use portable::macros::upstream::core_macros as portable_core_macros;
pub(crate) use portable::macros::upstream::state_macros as portable_state_macros;
pub(crate) use portable::macros::upstream::when_let as portable_when_let;
#[cfg(suss_host)]
pub use portable::session::expression as portable_expression;
#[cfg(suss_host)]
pub use portable::macros::data as portable_macro_data;
#[cfg(suss_host)]
pub use portable::macros::graph as portable_macro_graph;
#[cfg(suss_host)]
pub use portable::macros::host as portable_macros;
#[cfg(suss_host)]
pub(crate) use portable::session::module_cache as portable_module_cache;
#[cfg(suss_host)]
pub use portable::session::project as portable_project;
pub(crate) use portable::macros::record::emitter as portable_record_emitter;
#[cfg(suss_host)]
pub(crate) use portable::macros::record::factories as portable_record_factories;
#[cfg(suss_host)]
pub(crate) use portable::macros::record::label as portable_record_label;
pub(crate) use portable::macros::record::protocol_facts as portable_record_protocol_facts;
pub(crate) use portable::macros::record::public as portable_record_public;
#[cfg(suss_host)]
pub use portable::session::repl as portable_repl;
#[cfg(suss_host)]
pub use portable::session as portable_session;

pub use config::{SussConfig, WorldConfig};
pub use error::{CompileError, CompileResult};

/// Result of compiling an expression
#[derive(Debug)]
pub struct CompiledExpr {
    /// Entry module bytes. Shared-ABI expressions also require the dependency
    /// bundle in `prepared`; use `execute` rather than instantiating these alone.
    pub wasm: Vec<u8>,
    /// Whether this is a WASM Component (true) or core module (false)
    pub is_component: bool,
    #[cfg(suss_host)]
    pub prepared: Option<portable_expression::ExpressionArtifact>,
}

#[cfg(suss_host)]
impl CompiledExpr {
    pub fn execute(
        self,
        session: &mut portable_session::Session,
    ) -> Result<Option<portable_session::SessionValue>, portable_session::SessionError> {
        self.execute_with_core(session, |_| Ok(()))
            .map(|(value, ())| value)
    }

    pub fn execute_with_core<T>(
        self,
        session: &mut portable_session::Session,
        core_ready: impl FnOnce(
            &mut portable_session::Session,
        ) -> Result<T, portable_session::SessionError>,
    ) -> Result<(Option<portable_session::SessionValue>, T), portable_session::SessionError> {
        self.prepared
            .ok_or_else(|| {
                portable_session::SessionError::Host(wasmtime::Error::msg(
                    "This prototype artifact has no shared-ABI expression bundle",
                ))
            })?
            .execute_with_core(session, core_ready)
    }
}

use wit_parser::Resolve;

/// The Suss static compiler: expression artifacts and AOT components, all
/// through the compiled Macro/Runtime pipeline and the shipped bootstrap.
pub struct Compiler {}

impl Compiler {
    /// Prepare host-owned ABI2 expression artifacts through isolated compiled
    /// macros. Runtime initializers run only when the returned artifact executes.
    #[cfg(suss_host)]
    pub fn prepare_expression(
        &mut self,
        source: &str,
        source_paths: &[std::path::PathBuf],
    ) -> CompileResult<portable_expression::ExpressionArtifact> {
        self.prepare_expression_with_compile_fuel(source, source_paths, None)
    }
    /// Prepare an expression with an explicit compilation-only allowance.
    #[cfg(suss_host)]
    pub fn prepare_expression_with_compile_fuel(
        &mut self,
        source: &str,
        source_paths: &[std::path::PathBuf],
        compile_fuel: Option<u64>,
    ) -> CompileResult<portable_expression::ExpressionArtifact> {
        portable_expression::prepare_with_compile_fuel(source, source_paths, compile_fuel)
            .map_err(|error| CompileError::Semantic(error.to_string()))
    }
    /// Create a new compiler instance.
    pub fn new() -> Self {
        Self {}
    }

    /// Compile an expression bundle using the cached compiled core bootstrap.
    /// User macros execute in an isolated compiled phase; Runtime initialization
    /// is deferred. This is a fresh compilation, not a source-replaying REPL.
    #[cfg(suss_host)]
    pub fn compile_expr_cached(&mut self, expr_source: &str) -> CompileResult<CompiledExpr> {
        self.compile_expression_with_fuel(expr_source, None)
    }

    /// Compile a cached expression bundle with an explicit compilation allowance.
    #[cfg(suss_host)]
    pub fn compile_expr_cached_with_compile_fuel(
        &mut self, expr_source: &str, compile_fuel: Option<u64>,
    ) -> CompileResult<CompiledExpr> {
        self.compile_expression_with_fuel(expr_source, compile_fuel)
    }

    /// Prepare a native expression through the common compiled macro pipeline.
    /// Runtime initializers are deferred until `CompiledExpr::execute`; the
    /// complete bundle, not its entry-module inspection copy, is executable.
    /// Each call has an isolated Macro session and fresh user compilation. The
    /// reproducible compiled core bootstrap is shared with the cached entrypoint.
    #[cfg(suss_host)]
    pub fn compile_expr_with_info(&mut self, expr_source: &str) -> CompileResult<CompiledExpr> {
        self.compile_expr_with_compile_fuel(expr_source, None)
    }

    /// Prepare an uncached expression with an explicit compilation allowance.
    /// None preserves the default; Some(0) is explicit. Runtime fuel is unchanged.
    #[cfg(suss_host)]
    pub fn compile_expr_with_compile_fuel(
        &mut self, expr_source: &str, compile_fuel: Option<u64>,
    ) -> CompileResult<CompiledExpr> {
        self.compile_expression_with_fuel(expr_source, compile_fuel)
    }

    #[cfg(suss_host)]
    fn compile_expression_with_fuel(
        &mut self, expr_source: &str, compile_fuel: Option<u64>,
    ) -> CompileResult<CompiledExpr> {
        let prepared = self.prepare_expression_with_compile_fuel(
            expr_source, &[std::path::PathBuf::from("src")], compile_fuel,
        )?;
        let wasm = prepared
            .modules()
            .last()
            .expect("expression bootstrap module")
            .to_vec();
        Ok(CompiledExpr {
            wasm,
            is_component: false,
            prepared: Some(prepared),
        })
    }

    /// Compile Suss source code to a WASM component
    ///
    /// # Arguments
    ///
    /// * `source` - Suss source code
    /// * `wit_source` - WIT world definition
    ///
    /// # Returns
    ///
    /// The compiled WASM component bytes
    pub fn compile(&mut self, source: &str, wit_source: &str) -> CompileResult<Vec<u8>> {
        self.compile_with_compile_fuel(source, wit_source, None)
    }

    /// Compile with an explicit cumulative compilation allowance. Runtime execution
    /// fuel and the default used by `compile` are unchanged; Some(0) is explicit.
    pub fn compile_with_compile_fuel(
        &mut self, source: &str, wit_source: &str, compile_fuel: Option<u64>,
    ) -> CompileResult<Vec<u8>> {
        #[cfg(suss_host)]
        {
            // Resolve the world before entering the effectful Macro phase.
            let mut resolve = Resolve::new();
            let package = resolve
                .push_str("world.wit", wit_source)
                .map_err(|error| CompileError::Wit(error.to_string()))?;
            let world = resolve
                .select_world(&[package], None)
                .map_err(|error| CompileError::Wit(error.to_string()))?;
            portable::aot::validate_boundary(&resolve, world)
                .map_err(|error| CompileError::Unsupported(error.to_string()))?;
            let bindings = portable::aot::resource_api_symbols(&resolve, world)
                .map_err(|error| CompileError::Unsupported(error.to_string()))?;
            let source_paths = [std::path::PathBuf::from("src")];
            for symbol in &bindings {
                let namespace = symbol.namespace.as_deref().expect("qualified boundary API");
                if portable::resolve::locate_source_if_present(namespace, &source_paths, 0..0)
                    .map_err(|error| CompileError::Semantic(error.to_string()))?.is_some()
                {
                    return Err(CompileError::Semantic(format!(
                        "Boundary API namespace {namespace} is owned by a source module"
                    )));
                }
            }
            let fragments =
                portable_aot::prepare_source_with_bindings(
                    source, &source_paths, compile_fuel, &bindings, &resolve, world,
                )
                    .map_err(|error| CompileError::Semantic(error.to_string()))?;
            let mappings = portable::aot::source_export_mappings(&fragments, &resolve, world, &[])
                .map_err(|error| CompileError::ExportMismatch(error.to_string()))?;
            portable::aot::component(&fragments, &resolve, world, &mappings)
                .map_err(|error| CompileError::Component(error.to_string()))
        }
        #[cfg(not(suss_host))]
        {
            let _ = (source, wit_source, compile_fuel);
            Err(CompileError::Unsupported(
                "Compiled source macro execution requires the native compiler host".into(),
            ))
        }
    }

    /// Compile a source file to its unambiguous selected WIT world using
    /// isolated compiled macros, preserving the original source filename.
    /// Dependencies resolve from `src`; Runtime initializers execute in the host.
    pub fn compile_files(&mut self, source_path: &str, wit_path: &str) -> CompileResult<Vec<u8>> {
        self.compile_files_with_compile_fuel(source_path, wit_path, None)
    }

    /// Compile a file with an explicit compilation allowance, retaining filename
    /// provenance and typed I/O/WIT errors. None and Runtime defaults are unchanged.
    pub fn compile_files_with_compile_fuel(
        &mut self, source_path: &str, wit_path: &str, compile_fuel: Option<u64>,
    ) -> CompileResult<Vec<u8>> {
        #[cfg(suss_host)]
        {
            portable_aot::compile_file_typed_with_compile_fuel(
                std::path::Path::new(source_path),
                std::path::Path::new(wit_path),
                None,
                &[std::path::PathBuf::from("src")],
                &[],
                compile_fuel,
            )
        }
        #[cfg(not(suss_host))]
        {
            let _ = (source_path, wit_path, compile_fuel);
            Err(CompileError::Unsupported(
                "Public file compilation requires the native compiled macro host".into(),
            ))
        }
    }

    /// Resolve an entry namespace and its phase dependencies from the configured
    /// source paths, compiling the selected WIT world without replaying sources.
    pub fn compile_with_namespaces(
        &mut self,
        entry_ns: &str,
        src_paths: &[std::path::PathBuf],
        wit_path: &str,
    ) -> CompileResult<Vec<u8>> {
        #[cfg(suss_host)]
        {
            portable_aot::compile_namespace_typed(
                entry_ns,
                std::path::Path::new(wit_path),
                None,
                src_paths,
                &[],
            )
        }
        #[cfg(not(suss_host))]
        {
            let _ = (entry_ns, src_paths, wit_path);
            Err(CompileError::Unsupported(
                "Public namespace compilation requires the native compiled macro host".into(),
            ))
        }
    }

    /// Compile source containing the requested namespace and its `-main` var
    /// to the pinned official asynchronous WASI command profile.
    ///
    /// Native compilation uses the shared compiled Macro/Runtime pipeline and
    /// resolves dependencies from `src`. Runtime initializers execute only in
    /// the artifact host. Ordinary completion succeeds; explicit exit uses the
    /// command status policy.
    pub fn compile_for_main(&mut self, source: &str, main_ns: &str) -> CompileResult<Vec<u8>> {
        self.compile_for_main_with_compile_fuel(source, main_ns, None)
    }

    /// Compile an official command with an explicit compilation allowance.
    /// None preserves the default; Some(0) is explicit. Runtime fuel is unchanged.
    pub fn compile_for_main_with_compile_fuel(
        &mut self, source: &str, main_ns: &str, compile_fuel: Option<u64>,
    ) -> CompileResult<Vec<u8>> {
        #[cfg(suss_host)]
        {
            portable_aot::compile_main_source_with_compile_fuel(
                source,
                None,
                main_ns,
                &[std::path::PathBuf::from("src")],
                compile_fuel,
            )
            .map_err(CompileError::Semantic)
        }
        #[cfg(not(suss_host))]
        {
            let _ = (source, main_ns, compile_fuel);
            Err(CompileError::Unsupported(
                "Public command compilation requires the native compiled macro host".into(),
            ))
        }
    }

    /// Compile the configured selected worlds through isolated compiled phases.
    /// Namespace entries, selected WIT worlds and explicit export mappings share
    /// the CLI project rules. Return all artifacts without publishing output.
    pub fn compile_project(
        &mut self,
        config: &SussConfig,
        world: Option<&str>,
    ) -> CompileResult<std::collections::HashMap<String, Vec<u8>>> {
        #[cfg(suss_host)]
        {
            portable_project::compile_project_typed(config, world)
                .map(|artifacts| artifacts.into_iter().collect())
        }
        #[cfg(not(suss_host))]
        {
            let _ = (config, world);
            Err(CompileError::Unsupported(
                "Public project compilation requires the native compiled macro host".into(),
            ))
        }
    }
}

impl Default for Compiler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(all(test, not(suss_generator)))]
mod deftype_tests {
    use super::*;

    #[test]
    fn test_deftype_basic() {
        let mut compiler = Compiler::new();
        let source = "(deftype Point [x y]) 42";
        let result = compiler.compile_expr_with_info(source);
        if let Err(e) = &result {
            eprintln!("Compilation error: {:?}", e);
        }
        assert!(result.is_ok(), "Should compile successfully");
    }

    #[test]
    fn test_deftype_constructor() {
        let mut compiler = Compiler::new();
        let source = "(deftype Point [x y]) (->Point 10 20)";
        let result = compiler.compile_expr_with_info(source);
        if let Err(e) = &result {
            eprintln!("Compilation error: {:?}", e);
        }
        assert!(result.is_ok(), "Should compile successfully");
    }

    #[test]
    fn test_deftype_field_access() {
        let mut compiler = Compiler::new();
        let source = "(deftype Point [x y]) (.-x (->Point 10 20))";
        let result = compiler.compile_expr_with_info(source);
        if let Err(e) = &result {
            eprintln!("Compilation error: {:?}", e);
        }
        assert!(result.is_ok(), "Should compile successfully");
    }

    #[test]
    fn test_deftype_typed_i32_fields() {
        let mut compiler = Compiler::new();
        let source =
            "(deftype Vec2 [^i32 x ^i32 y]) (+ (.-x (->Vec2 100 200)) (.-y (->Vec2 100 200)))";
        let result = compiler.compile_expr_with_info(source);
        if let Err(e) = &result {
            eprintln!("Compilation error: {:?}", e);
        }
        assert!(result.is_ok(), "Should compile typed i32 fields");
    }

    #[test]
    fn test_deftype_typed_f64_field() {
        let mut compiler = Compiler::new();
        let source = "(deftype Floaty [^f64 val]) (.-val (->Floaty 3.14))";
        let result = compiler.compile_expr_with_info(source);
        if let Err(e) = &result {
            eprintln!("Compilation error: {:?}", e);
        }
        assert!(result.is_ok(), "Should compile typed f64 field");
    }

    #[test]
    fn test_deftype_mixed_fields() {
        let mut compiler = Compiler::new();
        // Mixed: i32 typed field + eqref (default) field
        let source = r#"(deftype Mixed [^i32 count name]) (.-count (->Mixed 42 "test"))"#;
        let result = compiler.compile_expr_with_info(source);
        if let Err(e) = &result {
            eprintln!("Compilation error: {:?}", e);
        }
        assert!(result.is_ok(), "Should compile mixed field types");
    }

    #[test]
    fn test_deftype_with_protocol() {
        let mut compiler = Compiler::new();
        // Define a type with protocol implementation
        let source = r#"
            (deftype Counter [^i32 value]
              ICounted
              (-count [this] (.-value this)))
            (-count (->Counter 42))
        "#;
        let result = compiler.compile_expr_with_info(source);
        if let Err(e) = &result {
            eprintln!("Compilation error: {:?}", e);
        }
        assert!(result.is_ok(), "Should compile deftype with protocol");
    }

    #[test]
    fn test_deftype_rejects_metadata_on_a_number() {
        let mut compiler = Compiler::new();
        // The prototype's `^:type-id N` reserved-id convention is not part of
        // the design; metadata cannot apply to a number (design section 4).
        let source =
            "(deftype ^:type-id 39 CustomNode [data]) (instance? CustomNode (->CustomNode 42))";
        let error = match compiler.compile_expr_with_info(source) {
            Ok(_) => panic!("metadata on a number literal must not compile"),
            Err(error) => error.to_string(),
        };
        assert!(
            error.contains("Metadata requires a symbol or collection at bytes 19..21"),
            "unexpected diagnostic: {error}"
        );
    }

    #[test]
    fn test_deftype_mutable_field() {
        let mut compiler = Compiler::new();
        let source = r#"
            (deftype MutableBox [^:mutable val])
            (let [b (->MutableBox 10)]
              (set! (.-val b) 99)
              (.-val b))
        "#;
        let result = compiler.compile_expr_with_info(source);
        if let Err(e) = &result {
            eprintln!("Compilation error: {:?}", e);
        }
        assert!(result.is_ok(), "Should compile mutable field set");
    }
}
