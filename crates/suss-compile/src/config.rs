//! Configuration file parser for deps.sus
//!
//! Parses EDN configuration files similar to Clojure's deps.edn.
//!
//! # Example deps.sus
//!
//! ```clojure
//! {:worlds
//!  {:my-app/v1 {:wit "wit/my-app.wit"
//!               :output "target/my-app-v1.wasm"}
//!   :my-app/v2 {:wit "wit/my-app-v2.wit"
//!               :output "target/my-app-v2.wasm"}}
//!  :src-paths ["src"]
//!  :deps
//!  {:wasi/random "0.2.4"
//!   :wasi/cli "0.2.4"}}
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use suss_core::{Edn, Symbol};
use suss_reader::ParserState;

use crate::error::{CompileError, CompileResult};

/// Configuration loaded from deps.sus
#[derive(Debug, Clone)]
pub struct SussConfig {
    /// World definitions (world-name -> world config)
    pub worlds: HashMap<String, WorldConfig>,
    /// Source roots, resolved relative to the configuration directory.
    pub src_paths: Vec<PathBuf>,
    /// When supplied, restrict implicit gen-world scanning to project roots.
    /// Explicit entry selection and requires still check all source roots.
    pub discovery_paths: Option<Vec<PathBuf>>,
    /// Dependencies (package-name -> version)
    pub deps: HashMap<String, String>,
    /// Base directory (where deps.sus is located)
    pub base_dir: PathBuf,
    /// Persistent build directory (`:build-dir`), resolved like source roots.
    pub build_dir: Option<PathBuf>,
    /// Project-level Binaryen optimization default (`:optimize`, `#379`).
    pub optimize: Option<crate::portable::aot::optimize::OptimizeConfig>,
}

/// Configuration for a single world
#[derive(Debug, Clone)]
pub struct WorldConfig {
    /// Source gen-world identity inherited by a named output.
    pub source_world: Option<String>,
    /// Runtime roots apply only to this output.
    pub link: crate::portable::aot::LinkOptions,
    /// Package this world as a browser module directory.
    pub browser: bool,
    /// Path to the WIT file (relative to base_dir)
    pub wit: PathBuf,
    /// Output path for compiled component (relative to base_dir)
    /// Required to write the component. A deps.edn world can leave it to the
    /// named builds that inherit the world.
    pub output: Option<PathBuf>,
    /// Explicit entry namespace; absent retains gen-world source discovery.
    pub namespace: Option<String>,
    /// Selected world within the resolved WIT package graph.
    pub wit_world: Option<String>,
    /// Exact exported WIT path to qualified source var mappings.
    pub exports: Vec<(String, Symbol)>,
    /// Derive the selected world's pinned WASI imports from WIT.
    pub wasi_imports: bool,
    /// Exact imported WIT paths to qualified Runtime vars.
    pub imports: Vec<(String, Symbol)>,
    /// Optional per-world Binaryen optimization override (`:optimize`, `#379`).
    /// `None` inherits the project-level `:optimize`; `Some(None)` disables it.
    pub optimize: Option<Option<crate::portable::aot::optimize::OptimizeConfig>>,
}

impl SussConfig {
    /// Load configuration from a deps.sus file
    pub fn load(path: &Path) -> CompileResult<Self> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| CompileError::Io(format!("Failed to read {}: {}", path.display(), e)))?;
        crate::build_cache::inputs::file(path, content.as_bytes());

        let base_dir = path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));

        Self::parse(&content, base_dir)
    }

    /// Parse configuration from EDN string
    pub fn parse(content: &str, base_dir: PathBuf) -> CompileResult<Self> {
        let mut parser_state = ParserState::new("suss");
        let edn = suss_reader::parse(content, &mut parser_state)
            .map_err(|e| CompileError::Config(format!("Failed to parse deps.sus: {}", e)))?;

        Self::from_edn(&edn, base_dir)
    }

    /// Convert EDN to config struct
    fn from_edn(edn: &Edn, base_dir: PathBuf) -> CompileResult<Self> {
        let map = match edn {
            Edn::Map(pairs) => pairs,
            _ => return Err(CompileError::Config("deps.sus must be a map".into())),
        };

        let mut worlds = HashMap::new();
        let mut src_paths = vec![base_dir.join("src")]; // Default src path
        let mut deps = HashMap::new();
        let mut build_dir = None;
        let mut optimize = None;

        for (key, value) in map {
            match key {
                Edn::Keyword(kw) => match kw.name.as_str() {
                    "worlds" => {
                        worlds = Self::parse_worlds(value)?;
                    }
                    "src-paths" => {
                        src_paths = Self::parse_src_paths(value, &base_dir)?;
                    }
                    "deps" => {
                        deps = Self::parse_deps(value)?;
                    }
                    "build-dir" => match value {
                        Edn::String(path) => build_dir = Some(base_dir.join(path)),
                        _ => {
                            return Err(CompileError::Config(
                                ":build-dir must be a string path".into(),
                            ))
                        }
                    },
                    "optimize" => {
                        optimize = Self::parse_optimize(value)?;
                    }
                    other => {
                        // Ignore unknown keys for forward compatibility
                        eprintln!("Warning: Unknown key in deps.sus: {}", other);
                    }
                },
                _ => {
                    return Err(CompileError::Config(
                        "deps.sus keys must be keywords".into(),
                    ))
                }
            }
        }

        Ok(SussConfig {
            worlds,
            src_paths,
            discovery_paths: None,
            deps,
            base_dir,
            build_dir,
            optimize,
        })
    }

    fn parse_optimize(
        value: &Edn,
    ) -> CompileResult<Option<crate::portable::aot::optimize::OptimizeConfig>> {
        use crate::portable::aot::optimize::{OptLevel, OptimizeConfig};
        match value {
            Edn::Bool(false) | Edn::Nil => Ok(None),
            Edn::Bool(true) => Ok(Some(OptimizeConfig::default())),
            Edn::Keyword(kw) => match kw.name.as_str() {
                "none" | "off" => Ok(None),
                other => Ok(Some(OptimizeConfig {
                    level: OptLevel::parse(other).map_err(CompileError::Config)?,
                    closed_world: false,
                    merge_sources: false,
                })),
            },
            Edn::Map(pairs) => {
                let mut cfg = OptimizeConfig::default();
                for (k, v) in pairs {
                    let Edn::Keyword(kw) = k else {
                        return Err(CompileError::Config(
                            ":optimize map keys must be keywords".into(),
                        ));
                    };
                    match kw.name.as_str() {
                        "level" => {
                            let s = match v {
                                Edn::Keyword(level_kw) => level_kw.name.as_str(),
                                Edn::String(level_s) => level_s.as_str(),
                                _ => {
                                    return Err(CompileError::Config(
                                        ":optimize :level must be a keyword or string (O2, O3, Os)"
                                            .into(),
                                    ));
                                }
                            };
                            cfg.level = OptLevel::parse(s).map_err(CompileError::Config)?;
                        }
                        "merge-sources" => match v {
                            Edn::Bool(b) => cfg.merge_sources = *b,
                            _ => return Err(CompileError::Config(
                                ":optimize :merge-sources must be a boolean".into(),
                            )),
                        },
                        "closed-world" => match v {
                            Edn::Bool(b) => cfg.closed_world = *b,
                            _ => {
                                return Err(CompileError::Config(
                                    ":optimize :closed-world must be a boolean".into(),
                                ));
                            }
                        },
                        other => {
                            return Err(CompileError::Config(format!(
                                "Unknown :optimize option :{other}"
                            )));
                        }
                    }
                }
                Ok(Some(cfg))
            }
            _ => Err(CompileError::Config(
                ":optimize must be a boolean, keyword (:release, :O2, :O3, :Os, :none), or map"
                    .into(),
            )),
        }
    }

    fn parse_worlds(value: &Edn) -> CompileResult<HashMap<String, WorldConfig>> {
        let map = match value {
            Edn::Map(pairs) => pairs,
            _ => return Err(CompileError::Config(":worlds must be a map".into())),
        };

        let mut worlds = HashMap::new();

        for (key, world_value) in map {
            let world_name = match key {
                Edn::Keyword(kw) => kw.to_string(), // Includes namespace if present
                _ => {
                    return Err(CompileError::Config(
                        "World names must be keywords".into(),
                    ))
                }
            };

            let world_config = Self::parse_world_config(world_value)?;
            worlds.insert(world_name, world_config);
        }

        Ok(worlds)
    }

    fn parse_world_config(value: &Edn) -> CompileResult<WorldConfig> {
        let map = match value {
            Edn::Map(pairs) => pairs,
            _ => return Err(CompileError::Config("World config must be a map".into())),
        };

        let mut source_world = None;
        let mut browser = false;
        let mut wit: Option<PathBuf> = None;
        let mut output: Option<PathBuf> = None;
        let mut namespace = None;
        let mut wit_world = None;
        let mut exports = Vec::new();
        let mut imports = Vec::new();
        let mut link = crate::portable::aot::LinkOptions::default();
        let mut wasi_imports = false;
        let mut optimize = None;

        for (key, val) in map {
            match key {
                Edn::Keyword(kw) => match kw.name.as_str() {
                    "world" => {
                        let Edn::Keyword(name) = val else {
                            return Err(CompileError::Config("Build :world must be a keyword".into()));
                        };
                        source_world = Some(name.to_string());
                    }
                    "tree-shake" => {
                        let Edn::Bool(enabled) = val else {
                            return Err(CompileError::Config(":tree-shake must be a boolean".into()));
                        };
                        link.tree_shake = Some(*enabled);
                    }
                    "keep-vars" | "keep-namespaces" => {
                        let (Edn::Set(items) | Edn::Vector(items)) = val else {
                            return Err(CompileError::Config(format!(":{} must be a vector or set of symbols", kw.name)));
                        };
                        for item in items {
                            match item {
                                Edn::Symbol(name) if kw.name == "keep-vars" && name.namespace.is_some() => {
                                    link.keep_vars.insert(name.to_string());
                                }
                                Edn::Symbol(name) if kw.name == "keep-namespaces" && name.namespace.is_none() => {
                                    link.keep_namespaces.insert(name.name.clone());
                                }
                                _ => return Err(CompileError::Config(format!("Invalid :{} symbol {item}", kw.name))),
                            }
                        }
                    }
                    "target" => match val {
                        Edn::Keyword(k) if k.namespace.is_none() && k.name == "browser" => browser = true,
                        Edn::Keyword(k) if k.namespace.is_none() && k.name == "component" => browser = false,
                        _ => return Err(CompileError::Config("World :target must be :component or :browser".into())),
                    },
                    "wit" => {
                        wit = Some(Self::parse_path(val)?);
                    }
                    "output" => {
                        output = Some(Self::parse_path(val)?);
                    }
                    "namespace" => {
                        namespace = Some(match val {
                            Edn::Symbol(name) if name.namespace.is_none() => name.name.clone(),
                            Edn::String(name) => name.clone(),
                            _ => return Err(CompileError::Config("World :namespace must be a namespace symbol or string".into())),
                        });
                    }
                    "wit-world" => {
                        let Edn::String(name) = val else {
                            return Err(CompileError::Config("World :wit-world must be a string".into()));
                        };
                        wit_world = Some(name.clone());
                    }
                    "imports" if matches!(val, Edn::Keyword(k) if k.namespace.is_none() && k.name == "wasi") => {
                        wasi_imports = true;
                    }
                    "exports" | "imports" => {
                        let direction = kw.name.as_str();
                        let Edn::Map(pairs) = val else { return Err(CompileError::Config(format!("World :{direction} must be a map"))); };
                        for (path, var) in pairs {
                            let (Edn::String(path), Edn::Symbol(var)) = (path, var) else { return Err(CompileError::Config(format!("World :{direction} maps WIT path strings to qualified source symbols"))); };
                            if path.is_empty() || var.namespace.is_none() { return Err(CompileError::Config(format!("World :{direction} needs nonempty paths and qualified source symbols"))); }
                            if direction == "imports" { imports.push((path.clone(), var.clone())); }
                            else { exports.push((path.clone(), var.clone())); }
                        }
                    }
                    "optimize" => {
                        optimize = Some(Self::parse_optimize(val)?);
                    }
                    _ => {}
                },
                _ => {}
            }
        }

        if wasi_imports && !imports.is_empty() {
            return Err(CompileError::Config("Choose either :imports :wasi or an explicit import map".into()));
        }
        link.validate().map_err(CompileError::Config)?;
        Ok(WorldConfig {
            source_world,
            link,
            browser,
            wit: wit.ok_or_else(|| CompileError::Config("World config missing :wit".into()))?,
            output,
            namespace,
            wit_world,
            exports,
            wasi_imports,
            imports,
            optimize,
        })
    }

    fn parse_src_paths(value: &Edn, base_dir: &Path) -> CompileResult<Vec<PathBuf>> {
        let vec = match value {
            Edn::Vector(items) => items,
            _ => return Err(CompileError::Config(":src-paths must be a vector".into())),
        };

        vec.iter()
            .map(|item| {
                let path = Self::parse_path(item)?;
                Ok(base_dir.join(path))
            })
            .collect()
    }

    fn parse_deps(value: &Edn) -> CompileResult<HashMap<String, String>> {
        let map = match value {
            Edn::Map(pairs) => pairs,
            _ => return Err(CompileError::Config(":deps must be a map".into())),
        };

        let mut deps = HashMap::new();

        for (key, val) in map {
            let pkg_name = match key {
                Edn::Keyword(kw) => kw.to_string(),
                _ => return Err(CompileError::Config("Dep names must be keywords".into())),
            };

            let version = match val {
                Edn::String(s) => s.clone(),
                _ => return Err(CompileError::Config("Dep versions must be strings".into())),
            };

            deps.insert(pkg_name, version);
        }

        Ok(deps)
    }

    fn parse_path(value: &Edn) -> CompileResult<PathBuf> {
        match value {
            Edn::String(s) => Ok(PathBuf::from(s)),
            _ => Err(CompileError::Config("Path must be a string".into())),
        }
    }

    /// Get absolute path for a world's WIT file
    pub fn wit_path(&self, world_name: &str) -> CompileResult<PathBuf> {
        let world = self
            .worlds
            .get(world_name)
            .ok_or_else(|| CompileError::Config(format!("World '{}' not found", world_name)))?;
        Ok(self.base_dir.join(&world.wit))
    }

    /// Get absolute path for a world's output file
    pub fn output_path(&self, world_name: &str) -> CompileResult<PathBuf> {
        let world = self
            .worlds
            .get(world_name)
            .ok_or_else(|| CompileError::Config(format!("World '{}' not found", world_name)))?;
        let output = world.output.as_ref().ok_or_else(|| {
            CompileError::Config(format!("World config missing :output for {world_name}"))
        })?;
        Ok(self.base_dir.join(output))
    }
}

#[cfg(all(test, not(suss_generator)))]
mod tests {
    use super::*;

    #[test]
    fn test_parse_simple_config() {
        let content = r#"
{:worlds
 {:my-app/v1 {:wit "wit/my-app.wit"
              :output "target/my-app.wasm"}}}
"#;
        let config = SussConfig::parse(content, PathBuf::from("/project")).unwrap();

        assert_eq!(config.worlds.len(), 1);
        assert!(config.worlds.contains_key(":my-app/v1"));

        let world = &config.worlds[":my-app/v1"];
        assert_eq!(world.wit, PathBuf::from("wit/my-app.wit"));
        assert_eq!(world.output, Some(PathBuf::from("target/my-app.wasm")));
    }

    #[test]
    fn test_parse_config_with_deps() {
        let content = r#"
{:worlds
 {:example/hello {:wit "hello.wit"
                  :output "hello.wasm"}}
 :deps
 {:wasi/random "0.2.4"
  :wasi/cli "0.2.4"}}
"#;
        let config = SussConfig::parse(content, PathBuf::from(".")).unwrap();

        assert_eq!(config.deps.len(), 2);
        assert_eq!(config.deps.get(":wasi/random"), Some(&"0.2.4".to_string()));
        assert_eq!(config.deps.get(":wasi/cli"), Some(&"0.2.4".to_string()));
    }

    #[test]
    fn test_parse_config_with_src_paths() {
        let content = r#"
{:worlds
 {:app/main {:wit "world.wit"
             :output "app.wasm"}}
 :src-paths ["src" "lib"]}
"#;
        let config = SussConfig::parse(content, PathBuf::from("/project")).unwrap();

        assert_eq!(config.src_paths.len(), 2);
        assert_eq!(config.src_paths[0], PathBuf::from("/project/src"));
        assert_eq!(config.src_paths[1], PathBuf::from("/project/lib"));
    }

    #[test]
    fn test_parse_multiple_worlds() {
        let content = r#"
{:worlds
 {:app/v1 {:wit "wit/v1.wit" :output "target/v1.wasm"}
  :app/v2 {:wit "wit/v2.wit" :output "target/v2.wasm"}}}
"#;
        let config = SussConfig::parse(content, PathBuf::from(".")).unwrap();

        assert_eq!(config.worlds.len(), 2);
        assert!(config.worlds.contains_key(":app/v1"));
        assert!(config.worlds.contains_key(":app/v2"));
    }

    #[test]
    fn test_parse_optimize_settings() {
        use crate::portable::aot::optimize::{OptLevel, OptimizeConfig};
        let parse = |opt: &str| {
            let content = format!(
                "{{:worlds {{:a {{:wit \"a.wit\" :output \"a.wasm\"}}}} :optimize {opt}}}"
            );
            SussConfig::parse(&content, PathBuf::from("."))
        };
        assert_eq!(parse("false").unwrap().optimize, None);
        assert_eq!(parse(":none").unwrap().optimize, None);
        assert_eq!(
            parse("true").unwrap().optimize,
            Some(OptimizeConfig {
                level: OptLevel::O3,
                closed_world: false,
                merge_sources: false,
            })
        );
        assert_eq!(
            parse(":release").unwrap().optimize,
            Some(OptimizeConfig {
                level: OptLevel::O3,
                closed_world: false,
                merge_sources: false,
            })
        );
        assert_eq!(
            parse(":Os").unwrap().optimize,
            Some(OptimizeConfig {
                level: OptLevel::Os,
                closed_world: false,
                merge_sources: false,
            })
        );
        assert_eq!(
            parse("{:level :O2 :closed-world true}").unwrap().optimize,
            Some(OptimizeConfig {
                level: OptLevel::O2,
                closed_world: true,
                merge_sources: false,
            })
        );
        assert!(parse(":invalid").is_err());
        assert!(parse("{:unknown true}").is_err());

        let per_world = SussConfig::parse(
            r#"{:optimize :release
                :worlds {:fast {:wit "a.wit" :output "a.wasm"}
                         :http {:wit "b.wit" :output "b.wasm" :optimize false}
                         :small {:wit "c.wit" :output "c.wasm" :optimize :Os}}}"#,
            PathBuf::from("."),
        )
        .unwrap();
        assert_eq!(per_world.worlds[":fast"].optimize, None);
        assert_eq!(per_world.worlds[":http"].optimize, Some(None));
        assert_eq!(
            per_world.worlds[":small"].optimize,
            Some(Some(OptimizeConfig {
                level: OptLevel::Os,
                closed_world: false,
                merge_sources: false,
            }))
        );
    }
}
