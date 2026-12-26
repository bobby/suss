# WASI applications

The [clock](clock/) example uses arguments, a timer and random bytes.
The [filesystem](filesystem/) and [sockets](sockets/) examples each include
the corresponding official WASI 0.3.1 import world in `api.wit`. Each
`deps.sus` maps its complete set of callable imports, including resource
methods, to application namespaces. The Suss code handles the results and
closes its resources.

## Native runner grants

The runner provides standard I/O, clocks and randomness. By default the guest
receives no host environment variables, filesystem preopens or network access.
A command receives its component path and command arguments. Explicit
`--invoke` calls receive their typed parameters and no runner argv.

Put grants before the component path. Use `--` to forward option-like
arguments to the guest.

| Option | Authority |
| --- | --- |
| `--dir HOST::/GUEST` | Open an existing directory read-only under an absolute guest name. Repeat for distinct guest paths. |
| `--dir-rw HOST::/GUEST` | Open a directory with read and write access. The guest can create, modify or remove files in it. |
| `--env NAME` | Copy one named Unicode variable from the caller. Missing variables are errors. Repeat for distinct names. |
| `--allow-loopback` | Enable TCP and UDP with a loopback address check. Wildcard binds, external addresses and host name resolution remain disabled. |

Bind a loopback address explicitly before connecting or sending. The pinned
host treats an implicit bind as a wildcard bind, which the runner denies.

A grant applies to the entire component. Pass only the directories and
variables it should be able to read. Entering a directory in the guest
namespace does not change the host working directory.

## Count file bytes

From `examples/wasi/filesystem`, with `suss` on the path, use a fresh directory.

```sh
suss compile --config deps.sus
sample=$(mktemp -d)
printf 'hello' > "$sample/input.txt"
printf 'another' > "$sample/other.txt"
suss run out.wasm
suss run --dir "$sample::/data" out.wasm
SUSS_INPUT=other.txt suss run --env SUSS_INPUT --dir "$sample::/data" out.wasm
```

The calls print `0`, `5` and `7`. The example opens a path relative to the first
preopen, reads chunks until EOF and checks the stream's completion future.
It returns zero for a missing directory, an open error or an empty file.
Use a WIT result to distinguish those cases in an application.

## Read and write UTF-8 text

The [text variant](filesystem/text-io.sus) uses the same world. From
`examples/wasi/filesystem`, build it in an empty temporary directory.

```sh
project=$(mktemp -d)
cp deps.sus api.wit "$project"
cp text-io.sus "$project/app.sus"
cd "$project"
mkdir data
suss compile --config deps.sus
SUSS_INPUT=output.txt suss run --dir-rw data::/data --env SUSS_INPUT out.wasm
```

This writes λ and appends 🙂, then returns the UTF-16 length, 3. With
`--dir` instead, the write fails and the example returns 99999. Missing
directories return zero. Set `SUSS_INPUT` to a different filename to read
it without writing. The special name `cancel.txt` starts a read and cancels
it after yielding once. A return value of 1 means cancellation was observed
and the directory was released. See the [text resource contract](../../docs/runtime/text-io.md).

## Bind an ephemeral port

From `examples/wasi/sockets`, run

```sh
suss compile --config deps.sus
suss run out.wasm
suss run --allow-loopback out.wasm
```

The first call returns zero for access denied. The second verifies that a
wildcard bind is denied, then returns the ephemeral port assigned on
`127.0.0.1`. The socket closes before the call returns. The example does
not listen for connections or contact a remote system.

## Invoke a service or middleware

From `examples/wasi`, compile the two projects and send one request at a time.

```sh
(cd service && suss compile --config deps.sus)
(cd middleware && suss compile --config deps.sus)
suss run --http /hello service/service.wasm
suss run --http /hello --next service/service.wasm middleware/middleware.wasm
suss run --http /missing --next service/service.wasm middleware/middleware.wasm
```

The [service](service/app.sus) responds to `/hello` with status 200 and the
body `hello`. The `/outbound` route passes the request to the HTTP client so
you can observe the local host’s denial. Other paths return 404 with
`missing`. The
[middleware](middleware/app.sus) forwards the request to the supplied
service and changes a successful 200 response to 202. It preserves the body
and leaves other status codes alone. Both projects include the official HTTP
world in their WIT file. Their `deps.sus` files select `:imports :wasi` to
[derive the import bindings](../../docs/runtime/wit-imports.md#wasi-projects)
for that world. The same host grants apply with either binding syntax.

`--http` sends an empty GET to the component in process. It accepts an
absolute path with an optional query. The request uses the authority
`localhost`. There is no listener or external HTTP connection. The runner
prints a status line followed by the response bytes as they arrive. It does
not print headers or trailers. HTTP status codes are ordinary responses.
Handler errors or body failures make the command fail and can leave partial
output.

Use `--next` for one downstream service. The runner validates the selected
handlers and imports before instantiation. Both components share the grants
provided on the command line. Outbound `wasi:http/client.send` is denied,
including when the separate loopback socket grant is present.

In HTTP mode guest standard streams use Wasmtime's defaults (closed input
and discarded output). The runner reserves stdout for the status and body.

## Check host support

Run `suss doctor` from any directory. It checks the locked WIT packages,
generates a probe for each stable world and validates all of its imports
against the native host. A stable link failure makes the command fail.
The pinned host lacks the optional `wasi:clocks/timezone@0.3.1` interface,
which gets a separate diagnostic. A component that requires it cannot run.

These probes require no grants and execute no guest code. They check types
and linking. Use the examples above to exercise calls and permissions.
