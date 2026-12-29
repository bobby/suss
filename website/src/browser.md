# Browser Packages

Suss compiles a WIT world to an ES module with TypeScript declarations. Neither
the build nor the page needs Node, a JVM or a bundler.

## Build and Serve

```sh
suss new browser demo/page
cd page
suss dev --build app
```

Open the printed address and call the exports, for example `(answer)`. Saving a
source file rebuilds the package and swaps the running instance. For deployment,
delete `dist`, run `suss compile`, and serve `index.html` with the whole `dist`
directory over HTTPS. Rebuilding leaves old files in `dist`. The page uses the generated module:

```js
import { initialize } from "./dist/index.js";

const app = await initialize();
console.log(app.answer()); // 42
app._util.stop();
```

Each call to `initialize` starts a separate instance. A WIT `u64` or `s64` is a
JavaScript `BigInt`, and an async WIT function returns a Promise.

## Use the DOM and Other Host Functions

A package has no access to the page by default. Its WIT world lists what it
imports, and your JavaScript passes those functions to `initialize`. Suss
provides a host for DOM text, events, GET requests, timers and the console. To
use it, copy [`browser.wit`](https://github.com/bobby/suss/blob/main/runtime/browser/browser.wit)
into your `wit/deps` directory and follow the
[host capabilities guide](https://github.com/bobby/suss/blob/main/docs/runtime/browser.md#browser-host-capabilities).

A named build can list its expected imports with `:host-imports`. The compiler
then rejects any others. Browser builds cannot embed `:providers`.

`suss dev` serves only builds without imports. For the rest, use
`suss watch --build app` with your own page.

## Reduce the Download

```sh
suss compile --build app --opt-level Os
```

This needs [Binaryen](installation.md). Browser builds already leave out unused
parts of Clojure's core. Add `--tree-shake` to also remove unused definitions
from your code and libraries.

## Limits

- Browsers need WebAssembly GC and exception handling. The test suite runs current
  Chromium, Firefox and WebKit builds. Shipping Safari and mobile browsers are untested.
- Exports are top-level functions with scalars, strings and byte lists. Records,
  resources and public streams cannot cross the JavaScript boundary.
- Suss code cannot call arbitrary JavaScript. Declare a typed import instead.

[Relay](https://github.com/bobby/suss/tree/main/examples/browser) is a complete
application. The [browser reference](https://github.com/bobby/suss/blob/main/docs/runtime/browser.md)
covers hosts, optimization and the exact versions tested.
