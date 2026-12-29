# Compiled native REPL frontend

The native `suss repl` command now owns one `portable_session::Session`, including
one long-lived Store/runtime and incremental fragment instances. It evaluates
each complete input once. Definition sources are not accumulated or replayed,
and display calls core's `pr-str` on the already-rooted result instead of
compiling a `pr-str` wrapper around the input (see [Display](#display)). The former source-replay frontend modules remain only
as development regression fixtures, not compiled into the shipped native command.

Interactive input uses the namespace prompt; redirected input prints results
without a banner or prompts. The actual portable reader supplies an explicit
continuation hint for unfinished collections, strings and prefixes. Complete
malformed inputs are reported immediately; incomplete EOF never executes a partial
input. Comment/discard-only input produces no result. Ctrl-C at readline discards
an unfinished input. On Unix, Ctrl-C (SIGINT) while an input executes interrupts
it in either phase (Runtime evaluation or macro expansion), prints
`Error: Interrupted` and returns to the prompt; effects before the interrupt are
not rolled back ([`repl_interrupt.rs`](../../crates/suss-cli/tests/repl_interrupt.rs)).
`suss repl --fuel <N>` sets both the program-evaluation and compilation operation
allowances. Both default to unlimited fuel. `--compile-fuel <N>` overrides the
compilation allowance independently of argument order:

```sh
suss repl --compile-fuel 10000000000
```

This limits compilation and macro work while leaving evaluation at its default. Input preparation consumes compilation fuel even when no macro
is invoked. These cumulative operation budgets use the existing host/guest
charges, including allocation work. Engine JIT time is outside that accounting;
fuel does not bound retained process memory. Increasing an allowance permits more
work and does not accelerate compilation. A successful
`:reset` preserves each phase's selected allowance; reset initialization must
also fit those allowances.

On a Unix terminal, SIGINT also wakes the interactive event loop while I/O
is pending. It discards the partial input and requests cancellation of pending
work. A `finally` block may itself await I/O during cleanup. The same session
can accept further input. See the [terminal regression](../../crates/suss-cli/tests/native_repl_async_pty.rs).

The native command now uses `Session::new_repl()`, loading the provenance-tracked
core artifact once per Store generation. [Atom storage](atoms.md) persists across
inputs; complete core compatibility remains unfinished.

Namespace commands `:load`, `:reload`, `:reload-all` and `:in-ns` accept one
namespace name; see [loading/reload policy](namespace-session.md).

`:quit` exits. `:reset` replaces the Store/runtime using the existing Session reset
contract. Language exceptions and source failures leave the REPL usable. A failed
initializer preserves its previous binding, while preceding arbitrary effects
remain. Captured function values retain their old behavior after global rebinding.

## Display

The REPL displays a result as Clojure's REPL prints one (#288):

- A value prints as core's `pr-str` prints it, so collections, seqs, records,
  types, arrays, strings, numbers and references print as in
  [printing](printing.md), and `print-method` methods apply. The session's
  `pr-str` is looked up once and called on the result; the input isn't
  compiled again. nil, true and false display directly. A session without core
  displays strings and numbers as the host formats them, and nothing else.
- A future or stream prints its state, such as `#<future pending>`, alone or
  inside a collection. Printing never awaits it.
- An input whose value is a `def`'s, such as `(def x 1)`, `defn`, `declare`,
  `defmacro` or `(let [] (def z 1))`, displays the var, `#'user/x`, without
  printing or realizing the value. `defonce` and `defmulti` display their var
  when they define it and nil when it already exists, as in Clojure.
  `defprotocol` displays the protocol's name, and `deftype` and `defrecord`
  the type.
- A thrown error with a message reports the message, such as `Error: Uncaught
  language exception: boom` for `(throw (ex-info "boom" {}))`. Any other thrown
  value is printed, such as `"s"` for `(throw "s")`.
- Printing runs guest code under a fresh evaluation allowance, the `--fuel`
  limit, as each input does. It costs roughly 50,000 fuel for each element of
  a collection, so under `--fuel 10000000` a vector of about 200 numbers is
  the largest that displays; a larger result reports
  "Evaluation fuel exhausted" after its input's effects have happened. The
  REPL's default is no limit. The printed text is limited to 8,388,608 UTF-16
  units, checked once printing finishes.

Differences from Clojure remain:

- Suss has no var objects. After `(declare d)` or a failed `def`, `d`
  displays `#<undefined>` and prints as nil inside a collection, where Clojure
  prints an `Unbound` object. Calling it throws "Attempting to call unbound
  fn", where Clojure's message also names the var: "Attempting to call unbound
  fn: #'user/d".
- Only a `def` reached through `do`, `let` and `binding` bodies, or one branch
  of an `if` whose other branch is nil, displays as a var. `(when c (def x
  nil))` and a first `(defonce x nil)` display nil, where Clojure displays the
  var.
- `extend-type` returns its last method, as the pinned ClojureScript does,
  which displays as `#object[Function]`; Clojure's returns nil. A function
  the compiler made has no name, so it prints as `Function`.
- `(type 1)` displays `#object[Number]`, since host types have no names yet
  ([type names](type-names.md)), and a `#js` object can't print yet, so
  `(js-obj)` reports a language error ([printing](printing.md)).
- Clojure prints a long or infinite seq as it goes. Suss prints a result only
  once `pr-str` returns, so `(range)` prints nothing and runs until
  interrupted with Ctrl-C or out of fuel.
- Lone surrogates in printed text display as `\uXXXX` escapes, since the
  terminal takes UTF-8.

The [display tests](../../crates/suss-cli/tests/repl_value_display.rs) drive
`suss repl` through piped input.

## Unix project sessions

Launch `suss -Srepro -A:dev repl` to use the selected basis. The commands
below work on project and library source paths, including cached Git
checkouts. They read top-level definitions without evaluating the file.
Use qualified names. The commands do not inspect dynamically created vars.

```clojure
:complete demo.
:complete demo.math/an
:doc demo.math/answer
:source demo.math/answer
:apropos swe
(doc m/answer)
(source m/answer)
(apropos "swe")
(dir demo.math)
(find-doc "answer")
```

Namespace completion lists source file candidates. Variable lookup uses
the active reader branches. Source prints the original definition, path,
line and revision. The parenthesized forms also accept aliases, referred
names and a `clojure.repl` prefix, and a Var you define with the same name
takes precedence. `(apropos "text")` and `(find-doc "text")` search every
source file for the text, not a regular expression. They cover functions in
clojure.core, bundled libraries and protocol methods. Core macros such as
`when` are built into the compiler and have no source or docstring here.

`clojure.repl` can also be required, including from a script. There, and
with a regular expression, its functions and macros look at the loaded Vars
instead of source files, so `doc` also describes functions typed at the prompt.
`source` needs a file and the prompt. `(pst)` prints the root cause of `*e` to
`*err*`, and `(pst e)` prints an exception and its causes. Suss keeps no stack
traces. `suss -e` answers a single helper call from source files too. Searching
the loaded Vars in a longer `-e` expression needs a larger `--fuel`. In a
component only `doc`, `pst` and `root-cause` work, because a component has no
list of its namespaces.

After editing a library, reload it with `(require 'demo.math :reload)` or
`:reload demo.math`. A changed macro needs its callers compiled again, so
use `:reload-all` on the namespace that calls it. That reads every
dependency again, including macro namespaces. Vars get new values, so an
atom held by `def` starts over and one held by `defonce` survives. Captured
functions keep their old code. If a source fails to compile, the previous
code stays in use. See [namespace sessions](namespace-session.md) for
failures during initialization.

A library that does not compile is reported as `path:line:column`, including
files in a Git checkout. An exception thrown while code runs has no source
position. Use `source` to find the function that threw it.

To add a source library for the current process, enter a single EDN map
on one line, then require the namespace normally.

```clojure
:add-libs {demo/math {:local/root "../math"}}
(require 'demo.math)
```

This uses the launch cache policy, including `--offline`. Only additions
that preserve existing libraries are accepted. Their source paths follow the
existing ones until a restart computes the ordinary order.
Failed resolution leaves the session unchanged. The command never edits
deps.edn or the lock. Restart after updating the manifest for version or
order changes, provider and capability changes, or a locked session.
A reset replaces the language state and retains the session paths.
A new process starts with the original project basis.

History stays in memory unless you set `SUSS_REPL_HISTORY` to a private
file you own. Interactive sessions append individual lines, including
commands, and read up to the last MiB on startup. Prefix a sensitive line
with a space to keep it off disk. Piped input bypasses history.

## Local nREPL

Run `suss -Srepro -A:dev nrepl --port 0` in a trusted project. Supply an
existing alias or omit `-A:dev`. Port zero selects an ephemeral port.
Connect to 127.0.0.1 using the printed port or the project .nrepl-port
file. The server refuses to replace an existing file. On Unix, SIGINT,
SIGTERM and closing the terminal remove the marker. After a crash check that the
old server is gone before removing a stale file.

**Anyone who can reach this port can execute code in your project.**
The transport is unauthenticated. Do not forward it, expose it through
a proxy, or use it on a machine with untrusted local users. The listener
accepts only IPv4 loopback connections.

Use `describe` to inspect the operation set. The server uses UTF-8
bencode dictionaries up to 4 MiB. Each connection owns its sessions.
Clone starts a fresh compiled Runtime and Macro pair with the launch
basis. Variables and pending work stay local to the original session.
Use the same connection for eval, load-file, interrupt and close.
An interrupt targets a running or waiting request by interrupt-id,
including a test run. Prior effects persist. Loading a file does not
change the current namespace. Up to eight clients can connect at once. Disconnect discards queued work and interrupts active
evaluation. A returned value is the final form's printed result.

For source queries use complete or completions, lookup or info,
ns-list, ns-vars and suss/source. Names resolve through the aliases and
referred names of the request's ns. lookup and info return the file, line,
arguments and docstring, including for Git libraries. A generated WIT
import points to its declaration. These operations read the project files
on disk. Names from clojure.core and the bundled libraries have
documentation but no file to open. `(doc name)`, `(source name)` and
`(apropos "text")` work as evaluated forms. Macroexpand runs in the compiled session. Use suss/test
with an explicit test namespace for a fresh, fuel-limited test run.
It reports case details, passed assertions and problems. Client-specific
middleware such as debugging and JVM inspection is unavailable.

These client operations were checked against a Git library and the server
above:

| Client | Working | Unavailable |
| --- | --- | --- |
| CIDER 2.0.1 | connect, load buffer, eval, output, errors, completion, `cider-find-var`, interrupt | eldoc, test runner, debugger and inspector, which need cider-nrepl |
| Conjure (f01c944, Neovim 0.13.0) | connect, eval buffer and form, completion, `K` documentation, go to definition, interrupt | operations provided by cider-nrepl, such as its test runner and debugger |
| Calva 2.0.598 (Generic connect sequence) | connect, load file, eval, output, errors, hover, completion, go to definition | interrupt, which first evaluates in the busy session and also hangs on nREPL 1.3.1 |

## Live component imports

On Unix, `suss repl --build c` selects the named provider graph.
`suss nrepl --build c` does the same for every editor session. For a
test invocation select `suss -A:test test --build c`. The build must name
a WIT world, a generated bindings namespace and explicit providers. In
the interchange example, require demo.host and call
`(demo.host/step 41)`. Component installation is confined to Runtime.
Resolution and inspection never instantiate providers.

Imports share the instances specified by the composition plan. The first
call creates the graph. Reloading a namespace retains the instance.
Reset creates a new Runtime identity and the next call creates fresh
provider state. Tests get their own graph. Restart to pick up provider
file, wiring or WIT changes. Live test mode rejects watch. Providers can
pass resources to each other. Reset discards them without running their
destructors.

An error names the binding, provider, export and component digest.
Arguments of the wrong type or range throw before the call and can be
caught, as in a packaged component. A provider trap ends the evaluation
and cannot be caught. After a trap, exhausted fuel or an interrupt the
graph stays stopped until reset. In nREPL, clone a new session instead. If the graph fails to start, the next
call tries again.
Ctrl-C and an nREPL interrupt end a provider call in progress.

The live adapter supports synchronous top-level functions of up to
16 s32, u32 or s64 parameters with one such result. Each call and
instantiation has a separate Wasmtime fuel ceiling (10 million unless
overridden with --fuel). One memory can hold 64 MiB, and all memories and
tables of the graph 256 MiB together. It grants no
host imports. Use the packaged component path for interfaces, resources,
async operations or explicit host grants. For example, a provider that
declares `:host-imports ["wasi:cli/environment@0.2.6"]` sees no variables
under `suss run --build app` until `--env NAME` grants one. Browser targets
reject live sessions and `:providers`. Pass those imports to `initialize`.
