# WASI 0.3.1 Applications

Suss targets the pinned **WASI 0.3.1** package graph: CLI, clocks, random, filesystem, sockets, and HTTP service/middleware components.

## Capability Grants (Least Privilege by Default)

The native `suss run` host provides standard I/O, clocks, and randomness. By default, a guest component receives **no** host environment variables, **no** filesystem preopens, and **no** network access.

Pass explicit grants before the component path:

| Option | Capability Granted |
| --- | --- |
| `--dir HOST::/GUEST` | Read-only preopen of `HOST` mapped to absolute guest path `/GUEST` (repeatable) |
| `--dir-rw HOST::/GUEST` | Preopen of `HOST` with read and write access (repeatable) |
| `--env NAME` | Copies one named environment variable into the guest (missing variable fails early; repeatable) |
| `--allow-loopback` | Enables TCP/UDP on loopback (`127.0.0.1` / `::1`) only; wildcard binds, external hosts, and DNS remain denied |

Example (from `examples/wasi/filesystem/`):

```sh
suss compile
suss run --dir "$PWD/data::/data" --env SUSS_INPUT out.wasm
```

## WASI 0.3.1 HTTP Service & Middleware

Any Suss project whose WIT file includes `wasi:http/service@0.3.1` or `wasi:http/middleware@0.3.1` can be invoked directly in-process with `suss run --http`:

```sh
(cd examples/wasi/service && suss compile)
(cd examples/wasi/middleware && suss compile)

suss run --http /hello examples/wasi/service/service.wasm
suss run --http /hello --next examples/wasi/service/service.wasm examples/wasi/middleware/middleware.wasm
```

- `--http PATH` sends an in-process GET request to `http://localhost<PATH>` and writes `HTTP <status>` followed by the streamed response body to stdout.
- `--next SERVICE.wasm` wires a downstream `wasi:http/handler@0.3.1` component for middleware testing.
- Outbound `wasi:http/client.send` is denied by default in the local runner.

## Checking Host Support with `suss doctor`

```sh
suss doctor
```

`suss doctor` generates and validates link probes for every stable world in the pinned WASI 0.3.1 graph (without executing guest code or granting capabilities), reports optional interface availability (such as `wasi:clocks/timezone@0.3.1`), and checks Binaryen (`wasm-opt` ≥ 133) for `--optimize`.
