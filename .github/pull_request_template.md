## Change

Describe the problem and resulting behavior.

## Implementation boundaries

For compiler or runtime changes, identify where Suss behavior, Rust lowering
and direct Wasm operations live. For a new or wider exception under
[ADR-0006](https://github.com/bobby/suss/blob/main/docs/adr/0006-implementation-boundaries.md),
link the owner's explicit approval obtained before implementation. Describe
the approved scope, fallback or failure tests, evidence and removal trigger.
Omit this section for unrelated changes.

## Issues

Use `Closes #N` for each issue whose full acceptance criteria this PR fulfills.
Use `Refs #N` for partial work. Explain remaining work for referenced issues.
For a stacked PR, retarget to the default branch after its predecessor lands;
GitHub ignores description closing keywords on other bases. Also include each
fully fulfilled `Closes #N` in a commit message and preserve it when squashing,
so the issue closes when that commit reaches the default branch.

## Validation

Record focused execution, required baseline results and material limitations.
Keep failures and ignored/manual tests explicit.

## Independent review

Record the dispatched review agent, significant fixes pushed, reviewed commit
and successful CI on the final head. Do not merge until the user authorizes it.
