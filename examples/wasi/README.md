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
