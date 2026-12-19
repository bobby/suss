# Read the command line and wait for a timer

From this directory, with the native `suss` binary on your path, run

```sh
suss compile --config deps.sus
suss run clock.wasm short
suss run clock.wasm normal
```

The calls print `4` and `16`. The application reads the first user argument
after the component path, waits one millisecond on the monotonic clock, then
requests that many random bytes and returns their count. The numeric result
is a value of the library export `run`. For a WASI command with a process exit
status, use `suss compile -m`.

[api.wit](api.wit) selects three official WASI interfaces. [deps.sus](deps.sus)
maps each function in those interfaces to a qualified Suss var. The compiler
uses the WIT declarations to bind `wait-for` and `wait-until` as asynchronous
calls. [app.sus](app.sus) awaits a pending call inside a Suss future. No copy
of the WIT dependencies or additional host library is needed.
