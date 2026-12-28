# Explicit WIT host functions

A selected WIT world can expose synchronous world and interface functions to
qualified Runtime vars. For example:

```wit
package example:counter;
world api {
  import increment: func(value: s64) -> s64;
  export run: func(value: s64) -> s64;
}
```

```clojure
(ns app)
(defn run [value] (host/increment value))
```

Compile a file with explicit mappings:

```sh
suss compile src/app.sus -w api.wit --wit-world api \
  --import increment=host/increment --export run=app/run -o app.wasm
```

Namespace compilation accepts the same flags. A project can declare the
mappings in `deps.edn`:

```clojure
{:paths ["src"]
 :suss/worlds
 {:app {:namespace app
        :wit "api.wit"
        :wit-world "api"
        :imports {"increment" host/increment}
        :exports {"run" app/run}
        :output "app.wasm"}}}
```

## Generating explicit Runtime mappings

Use `suss wit inspect api.wit --world api` to preview a deterministic EDN
view of a world. An input can be a WIT file, a package directory, a component
`.wasm` file, or a package declared in the project. For the counter above,
declare the following in `deps.edn`.

```clojure
{:suss/wit {example/counter {:local/root "api.wit"}}
 :suss/worlds
 {:app {:namespace app :wit example/counter :wit-world "api"
        :bindings host :exports {"run" app/run} :output "app.wasm"}}}
```

`:bindings host` derives the import `host/increment` for compilation.
Interface functions use `host.<interface>/<function>`. Resource members use
a further resource namespace segment and constructors use `make`. To override
one generated name, add a partial `:imports` map such as
`{"increment" host/step}` and use that Var in your source. The ordinary
compiler checks source namespace conflicts. Explicit export implementations
are required. Selecting a provider does not change these names.

```sh
suss wit bind --package example/counter --world api --namespace host -o api.edn
suss wit bind --package example/counter --world api --namespace host -o api.edn --check
suss wit inspect app.wasm --namespace host
```

Use `suss wit complete --world app host/` to list generated Runtime imports
whose qualified Var starts with the supplied prefix. Omit the prefix to
include all imports. The EDN result retains package versions, world, exact
WIT paths and signatures after applying project renames.

Use `suss analyze -n app --world app` to resolve the configured import Vars
and list them under `:suss/wit-imports` in the analysis document. A single
project world is selected implicitly. With multiple worlds, select one to
include its imports. Analysis supplies Runtime declarations without loading
providers or granting Macro access.

The output describes the package, world, WIT paths, parameters, result,
documentation and export templates. It is editor data and is never loaded
as a source namespace. Use `--rename increment=host/step` to preview a rename.
Two versions that would create the same Var require explicit renames.
`--check` fails on stale or missing data. The view includes a digest of the encoded WIT package so nested type changes invalidate it and implementation-only changes preserve it.
Generation refuses to replace
differing files, so regenerate into a fresh file for comparison. Export
templates are strings in the view. Implement them in your application.

## Supplying imports

The host program supplies the declared WIT functions when it instantiates the
component. Mapping changes participate in CLI cache keys. A mapped namespace
cannot hide a source module and its initialization. Macro code receives no host
provider. Runtime import functions are installed before user initialization, so
initializers may call them and ordinary source calls keep using the same vars.

Arguments and results use the [native WIT value mappings](wit-values.md).
Source functions can use normal collection operations on returned values.
Every argument is projected and validated before transfer allocation. Source
argument effects retain their normal left-to-right order when a boundary error
is caught. Imported results are copied into guest GC storage before argument
and result transfer buffers are released. Signatures above the canonical flat
limit use upstream indirect records; imported multi-flat results receive a
return-pointer parameter.

A typed WIT `result::err` is an ordinary value. Retire the Store after an error
escapes a component call or resource drop. Canonical traps poison the instance;
the pinned runtime's Rust resource-type lowering errors can also leave an
instance unenterable (see [resource handles](wit-resources.md)). See [error contexts](wit-error-contexts.md)
for copyable opaque references. [Typed futures](wit-futures.md) and [streams](wit-streams.md) have separate lifetime rules. The current route accepts synchronous freestanding world and interface
functions. Mixed automatic randomness, optimization and generalized async
imports have separate integration work. The public Rust file AOT API also has a
[serial pending ordinary-data route](wit-async-data.md).

The [malformed-response corpus](../../tests/fixtures/wit-malformed-responses/README.md)
executes raw provider faults through compiled Suss. It pairs valid controls with
string/list range and alignment faults, invalid encodings/chars/discriminants,
nested data faults and malformed indirect return frames. Independent Rust effect
traces verify canonical failures escape a source catch before its continuation;
a source-language exception has its own caught-error control. The corpus checks
actual decoded values and exact fault causes, validates the composed artifacts,
and retires each failed Store. Run it with
`cargo +stable test --locked -p suss-compile --test aot_wit -- wit_interop_malformed_responses:: --test-threads=2`.

`portable_aot_wit_imports` and `compiled_aot_host_imports` retain executing
controls for numeric/Unicode fidelity, nested and nominal values, ownership,
Macro isolation, initialization, configured providers and cache invalidation.
Their separate command receipts and source qualifications are retained under
`results/m5-wit-adapters/`.

Interface functions use `PUBLIC-INTERFACE-PATH#FUNCTION`, for example
`operations#touch` for `import operations: data`, or
`test:service/data@1.2.3#touch` for the package-qualified provider. Every function
in the resolved selected world needs an explicit mapping. A `use` declaration
can add its original interface provider as a dependency alongside a named alias;
map both resolved providers when they expose functions. Imported instances keep
their declared names, versions, `implements` annotations and exported data-type
identities. Shared nominal dependencies alias the actual earlier provider types
in upstream's topological import order. Unsupported resource declarations reject
before canonical value layout or source macro execution.

`portable_aot_wit_interface_imports` executes imported and exported instances,
two aliases of one interface, shared nominal dependencies, native record/flag
updates, and a non-suspending canonical async export calling a synchronous
provider. It separately checks authority and unsupported selected types before
source macro effects. General async suspension and resource lifetimes retain
their own acceptance gates.


Interfaces containing only supported data-type declarations carry schema
identity without granting function authority. They need no imported-function
mapping or runtime linker provider; the component still declares the original
schema instance. Their complete selected types are checked before source macro
effects. The executing controls include a native record/list update with exact
integer extrema and a schema-only instance beside the automatic randomness
capability. Ordinary function-bearing interfaces still require explicit mappings.

External IDs on supported world functions, interface instances and interface
members survive into component runtime metadata. Hosts may inspect that metadata
to choose providers or exports. Source mappings still use the declared public
WIT paths; an external ID supplies no additional call authority. The same name
encoder retains `implements` and external-ID annotations for the automatic
randomness instance. The focused executing controls select imports/exports by ID
and exchange native collections with exact integers and Unicode.


[Imported resource handles](wit-resources.md) have a bounded synchronous
constructor/method/static route with opaque carriers, explicit close and lexical
cleanup. Synchronous exports accept own/borrow parameters and return owners;
resource-only providers need no function mappings. Contextual provider aliases,
foreign resource dependencies and generalized async lifetimes remain gated.
The resource guide describes the ownership and borrow contracts. Data values
continue to use ordinary source collections.

## Official WASI dependencies

Application WIT can reference the pinned WASI CLI, clocks, random, filesystem,
sockets and HTTP packages by their exact `0.3.1` identities. The file and
directory loaders first use ordinary WIT resolution. A missing package matching
the [release lock](../../vendor/wasi/) can be resolved from the compiler's
embedded primary package sources. Other versions still require explicit
dependencies. A dependency supplies types and signatures. The selected world,
explicit mappings and host linker determine what the application can call.

For these interfaces, `--import` and project `:imports` use the WIT function
declaration to distinguish immediate values from pending calls. Map all
selected members, including those the application never calls. See the
[clock example](../../examples/wasi/clock/) for command arguments, random
bytes and an asynchronous timer on the native reference host. Resolving a
package alone does not establish support for all its resource operations or
the availability of a particular host capability.

The clock example selects the asynchronous adapter through its pending
clock imports. In a synchronous-only world the automatic
`wasi:random/random` provider still cannot be combined with explicit host
mappings. The compiler reports that combination before running source code.

## WASI projects

Use `:imports :wasi` in a project world to derive its callable imports from
the resolved WASI 0.3.1 interfaces. For example, the
[flagship service](../../examples/flagship/http-service/deps.edn) includes
`wasi:http/service@0.3.1` in its WIT world. Its bindings include the following.

| WIT declaration | Suss var |
| --- | --- |
| `client.send` | `client/send` |
| `fields` constructor | `fields/make` |
| `response.new` static function | `response/new` |
| `request.get-path-with-query` method | `request/get-path-with-query` |

Functions use the interface namespace. Constructors, methods and statics use
the resource namespace. WIT determines which calls suspend. Use an explicit
import map for other packages, world-level functions, name collisions or
custom names. The shorthand leaves exports and host permissions unchanged.
