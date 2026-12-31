# Automated code readability checks

This plan proposes how tog can enforce human-readable, maintainable Rust code
with established tools. It is a proposal for review. No lint configuration,
dependency, or production code changes as part of this document.

## Outcome

Automated checks should catch code that is structurally hard to read, while
leaving judgment calls to human or agent review. The current build gate
(`cargo fmt --check` and `cargo clippy -- -D warnings`) accepts code that is
unnecessarily difficult to read. The plan measures the gap, selects lints and
tools that support tog's principles, and proposes an incremental adoption path
that keeps the build green at each step.

## Findings from the current workspace

The workspace is Rust 1.97.1, edition 2024, 126 `.rs` files and about
26,700 lines. It sets `unsafe_code = "forbid"` and `clippy::all = "deny"` in
the workspace `Cargo.toml`, has no `rustfmt.toml`, and no `clippy.toml`.
`cargo fmt --check` and `cargo clippy -- -D warnings` pass today.

### How the build gate behaves with lints

The gate passes `-D warnings`. Any lint at `warn` level therefore fails the
build. Lints at `allow` level are silent. This shapes every recommendation
below: a lint can be enforced only when its current violations are fixed or
explicitly allowed at specific sites. Advisory checks must run as a separate
command without `-D warnings`.

`excessive_nesting` and `too_many_arguments` are in `clippy::all` (complexity
group). With `all = "deny"`, setting their thresholds in
`clippy.toml` immediately makes every violation a hard error. This is
verified: adding `excessive-nesting-threshold` alone fails the `tog-context`
build. The other lints studied are in `pedantic` or `restriction` and stay at
`allow` until explicitly enabled.

### Measured violations with proposed thresholds

Counts are unique source locations across `--all-targets --all-features`, with
separate production totals (test-only locations excluded):

| Lint | Threshold | Total | Production |
| --- | --- | --- | --- |
| `excessive_nesting` | 4 | 52 | 51 |
| `too_many_lines` | 60 | 41 | 22 |
| `cognitive_complexity` | 15 | 6 | 2 |
| `match_same_arms` | default | 4 | 4 |
| `single_match_else` | default | 3 | 3 |
| `if_not_else` | default | 3 | 3 |
| `similar_names` | default | 2 | 1 |
| `many_single_char_names` | default | 0 | 0 |
| `fn_params_excessive_bools` | default | 0 | 0 |
| `struct_excessive_bools` | default | 0 | 0 |

Threshold calibration for `excessive_nesting`:

| Threshold | Total | Production |
| --- | --- | --- |
| 1 | 852 | 675 |
| 3 | 139 | 131 |
| 4 | 52 | 51 |
| 5 | 14 | 14 |
| 6 | 0 | 0 |

Threshold calibration for `too_many_lines`:

| Threshold | Total | Production |
| --- | --- | --- |
| 60 | 41 | 22 |
| 80 | 22 | 13 |
| 100 | 10 | 5 |

The five `too_many_lines` production hits at threshold 100 are the long
functions that stand out most in review: `execute` in
`tog-cli/src/command_line.rs`, `invoke` in
`tog-engine/src/conversation_session.rs`, `validate_references` in
`tog-conversation/src/conversation/history.rs`, and the `process_event` and
`complete_response` stream functions in `tog-driver-openai/src/openai.rs`.

### Lizard measurements

Lizard (1.24.3, in nixpkgs) reports per-function metrics on production code:
651 functions. Twelve exceed cognitive complexity 15, seven exceed cyclomatic
complexity 15, and five take more than five parameters. Top offenders match
the long-function list above, with `invoke`
(`tog-engine/src/conversation_session.rs`) at cognitive complexity 53 and
`execute` (`tog-cli/src/command_line.rs`) at 40. Lizard's cognitive complexity
implements the SonarSource definition that Clippy's `cognitive_complexity`
approximates.

### Representative examples

The guard-arm layout from PR #68 occurs today in at least five production
sites, including `tog-cli/src/command_line.rs:290`,
`tog-driver-openrouter-responses/src/openrouter_responses.rs:275`, and
`tog-driver-gemini-interactions/src/gemini_interactions/usage.rs:35`. The
form is:

```rust
ConversationEventPayload::ModelSpecificEvent(_)
    if !verbosity.shows_auxiliary_messages() =>
{
    Ok(())
}
```

This is rustfmt's mandated output when the pattern plus guard exceeds the line
width. Rustfmt cannot move the guard into the body; the readable alternative is
a source-level restructure (see [before and after](#before-and-after)).

`match_same_arms` finds four genuine cases. `tog-context/src/instruction_path.rs:105`
is a clear win: `WorkingDirectoryUnavailable(source) => Some(source)` and the
combined `UnreadableInstructionFile { source, .. } |
InstructionFileLoad { source, .. } => Some(source)` arms share a body, and
combining all three patterns with `|` preserves the behavior and reads the
same. The other three need judgment: `tog-engine/src/conversation_session.rs:266`
documents a no-op model-specific event beside a wildcard,
`tog-driver-gemini-interactions/src/gemini_interactions/stream.rs:271` documents
which event types yield no batches, and
`tog-driver-openrouter-responses/src/openrouter_responses/stream.rs:709` can
merge `None` and `Some(_)` only after the guarded array arm. The latter three
would need `#[allow(..., reason = "...")]` or restructuring, so the lint is
useful but not silent.

`if_not_else` finds three identical `if !x.is_empty() { ... } else { ... }`
patterns in duplicated SSE dispatch code. Flipping the condition is a small
readability win and the fixes share a duplicated block.

`similar_names` finds `assets_directory` versus `asset_directory` in
`tog-store-local/src/file_asset_store/staged_asset.rs:56` and
`resume_output` versus `resumed_output` in `tog-cli/tests/command_line.rs`.
Each is a single-character difference in the same scope. Renaming resolves
them.

`single_match_else` finds three `Option` matches whose `None` arms build
fallbacks or run waits. `if let ... else` reads more directly for some of
them; for the deliberate fallback construction the lint's suggestion is a
judgment call, not a clear win.

`fn_params_excessive_bools`, `struct_excessive_bools`, and
`many_single_char_names` have zero violations today, so they can be enforced
immediately at no cost.

### What the numbers say

The codebase is already readable by default-configuration standards. The
readability lints add value only in specific places: long functions, deep
nesting in the provider streams, a handful of duplicated match arms, and a
couple of names. Most of the work is in the ~50 `excessive_nesting` hits at
threshold 4, most of which are in the provider stream state machines.

### The lint groups

`clippy::pedantic` produces about 340 warning messages and 312 unique source
locations today at default thresholds. Most are API-contract noise, not
readability: 118 `must_use_candidate`, 49 `missing_errors_doc`,
35 `needless_pass_by_value`. The readability-relevant pedantic lints are the
ones tabulated above and make up a small slice.

`clippy::nursery` is mostly not about readability: `missing_const_for_fn`
appears 75 times, and `redundant_pub_crate`, `derive_partial_eq_without_eq`,
and `option_if_let_else` appear nine times each. The first two do not improve
readability. `option_if_let_else` is the only nursery lint that touches
readability, but its preferred style is contested rather than clearly better.

`clippy::restriction` is considered per lint. `cognitive_complexity` lives here
now, and Clippy's documentation says it does not measure understanding.
Individual restriction lints such as `else_if_without_else` and
`multiple_inherent_impl` were measured (2 and 4 hits respectively) and are not
recommended: they enforce stylistic dogma rather than tog's principles.

### Check-by-check evaluation

| Check | Detects | Principle it supports | Verdict | Notes |
| --- | --- | --- | --- | --- |
| `match_same_arms` | Match arms with identical bodies | Clear, non-duplicated control flow | Enforce after fixing | 3 of 4 need judgment |
| `if_not_else` | Negated condition before an `else` | Direct control flow | Enforce after fixing | Machine-applicable |
| `similar_names` | Names differing by one character | Names communicate intent | Enforce after fixing | 1 production and 1 test site |
| `many_single_char_names` | Many single-character bindings | Descriptive names | Enforce now | Zero current hits |
| `fn_params_excessive_bools` | More than three bool parameters | Strong types over flags | Enforce now | Zero current hits |
| `struct_excessive_bools` | More than three bool fields | Strong types over flags | Enforce now | Zero current hits |
| `excessive_nesting` | Blocks nested beyond a threshold | Readable structure | Enforce at threshold 5, later 4 | Already part of `all` |
| `too_many_lines` | Functions over a line threshold | Readable functions | Enforce at 100, later 60 | 5 production functions |
| `cognitive_complexity` | Rough complexity proxy | Strong types and clear structure | Omit as a gate | Clippy documents it as unsuitable |
| `single_match_else` | Two-arm match convertible to `if let else` | Direct control flow | Advisory | Style preference |
| Lizard CogC / CCN | SonarSource complexity metrics | Quantifies densest code | Advisory report | No gate contribution |


## Recommended rustfmt and Clippy configuration

### rustfmt

Keep the default stable configuration. It is consistent with the 2024 style
guards and passes with zero diffs. No stable rustfmt option changes the
guard-arm layout, and none is in scope: `max_width = 120` would keep the
example on one line but changes 714 files; `match_arm_blocks`, `brace_style`,
and `control_brace_style` are unstable and nightly-only.

The outdented-brace layout is not acceptable even though rustfmt emits it.
Rustfmt cannot be configured to stop producing it for guarded arms whose
pattern and guard exceed the width. The fix is the source-level restructure:
move the condition into the arm body. rustfmt preserves that form, and it is
the readable layout (see [before and after](#before-and-after)). Track
rust-lang/rust#152763, the planned rustfmt change that will eventually keep
`=>` and `{` together.

### Alternative formatters

The user asked whether another formatter would encourage more readable output.
Three alternatives were tested against the real layout problem and real tog
code:

- **dprint with the rustfmt plugin** (`@dprint/rustfmt@0.8.0`) runs the same
  rustfmt engine as Wasm, but always enables rustfmt's unstable options
  (`match_arm_blocks`, `brace_style`, `control_brace_style`,
  `force_multiline_blocks`, `use_small_heuristics`, style edition 2027).
  None of them changes the guard-arm layout. The outdented brace is the
  Style-Guide shape for a guard on a pattern that exceeds the width, and
  rustfmt emits it in every configuration tested.
- **apfmt** (0.1.1 via dprint) is a different printer with 97 documented
  differences from rustfmt. On tog's 126 files, 42 differ. The differences
  are mostly neutral or taste-dependent: chains hug the `let` line, calls stay
  on one line where they fit, and closing delimiters compress (`}.boxed()`)
  where rustfmt grows a vertical chain. Some diffs read better, some denser;
  none addresses the guard-arm layout, because apfmt follows the Style Guide
  there too. Adoption cost is a second formatter, its Wasm plugin, and
  cross-tool agreement in the build gate.
- **prettyplease** (a code-generation library) renders the guard arm
  differently: it keeps `=> {` together and breaks the pattern instead. It is
  not a maintainable project formatter (no configuration, no check mode, no
  review story), so it is evidence that the layout is a Style-Guide choice,
  not a syntax requirement.

Conclusion: no alternative formatter fixes the outdented guard-arm layout.
The readability gain the user wants comes from the source-level restructure
(condition inside the arm body), which every formatter preserves, and from
tracking rust-lang/rust#152763, the rustfmt change that will eventually keep
`=> {` together. Keeping stable rustfmt is the lowest-cost base; apfmt and
dprint add a second formatter for no gain on the actual reported problem.

### Clippy

Enforce with `deny`, fixing current violations in the same change:

- `match_same_arms`: fix or allow the four cases, then deny.
- `if_not_else`: flip the three conditions, then deny. This also removes a
  duplicated SSE block worth noting.
- `similar_names`: rename the pair, then deny.
- `many_single_char_names`, `fn_params_excessive_bools`,
  `struct_excessive_bools`: deny now, zero fixes needed. These three directly
  support the "no single-letter names" and boolean-parameter standards.

Enable with thresholds after the code is reduced:

- `excessive_nesting` at threshold 5 (14 production fixes), later tightened to
  4. Because it is in `clippy::all`, the threshold alone flips it to hard
  errors; the enabling PR must fix or allow every current hit.
- `too_many_lines` at threshold 100 after splitting the five largest
  functions, then tightened toward 60. Splitting these must preserve
  responsibilities; see [undesirable incentives](#undesirable-incentives).

Do not enforce `cognitive_complexity`. Clippy's own documentation warns that
it is not a measure of understanding and was moved into `restriction` for
that reason. Lizard's cognitive complexity is the better signal where a number
is needed, and it is advisory.

## Recommended additional tooling

### Lizard as an advisory complexity report

Lizard is a maintained, established analyzer with Rust support and
SonarSource-style cognitive complexity. It is available in nixpkgs and adds
no Rust dependency. Use it as a periodic advisory report in development, not
in the build gate:

```console
nix shell nixpkgs#lizard --command \
  lizard -l rust -Ecognitive --CogC 15 crates
```

The report complements Clippy where the codebase is densest: the functions
Lizard flags overlap with those Clippy's readable lints (`too_many_lines`,
`excessive_nesting`) surface, and Lizard adds a cognitive-complexity number and
parameter counts. Because Lizard computes its own complexity value, it fills
the gap Clippy's `cognitive_complexity` intentionally does not.

Alternative standalone tools (rust-clippy's `cargo` group, `cargo-deny`,
`cargo-audit`) address correctness or dependencies, not readability. No other
established tool covers the readability lints here without overlapping
Clippy.

## Remaining gaps in automated validation

Deterministic checks cannot decide:

- Whether a function reads naturally from top to bottom.
- Whether responsibilities are apparent from names and structure.
- Whether a name communicates intent rather than the stored value.
- Whether implementation details obscure the conceptual model.
- Whether a simpler expression of the same behavior exists.
- Whether a guard belongs outside a match arm or inside its body.

These stay with the [agent-assisted review](#agent-assisted-review) rubric.
Clippy's `cognitive_complexity` is an explicit dead end for the metric gap:
its docs say to prefer `excessive_nesting` and `too_many_lines`.

## Before and after

Guard-arm restructure (the PR #68 example). Before:

```rust
ConversationEventPayload::Observation(observation)
    if observation.source() == source =>
{
    return Some(observation);
}
```

After:

```rust
ConversationEventPayload::Observation(observation) => {
    if observation.source() == source {
        return Some(observation);
    }
}
```

The after-form is a behavior-preserving restructure, because the arm body is an
early return and any non-matching guard simply moves on to the next arm. The
`observations` branch applied this restructure in `ConversationView::observation`
(commit `c959307`).

The current in-repo sites (e.g. `tog-cli/src/command_line.rs:290`,
`tog-driver-openrouter-responses/src/openrouter_responses.rs:275`, and the
mirrored Transport-error sites in the other drivers) restructure with care,
each in its own way:

- In `command_line.rs`, the guarded arm is the match's tail expression returning
  `io::Result<()>`. Moving the condition inside the body must preserve both the
  result type and the skip-when-hidden behavior; invert the condition and call
  the fallback explicitly, or extract the fallback into a named helper.
- In the Transport-error sites, the guard picks one of two arms for the same
  variant. A `Transport(_) => { if during_stream { ... } else { ... } }` form
  reads well and needs no duplicated pattern.
- In `usage.rs`, the guard distinguishes a consistent total from an
  inconsistent one. The condition inside the body duplicates the `None`
  outcome, so this site is the judgment case: restructure if the result reads
  better, and discuss the tradeoff in review if not.

So the convention is a goal, not a mechanical rule: move the condition inside
when the result reads more naturally, and keep the guard otherwise. Every
formatter tested (rustfmt in all editions and unstable options, apfmt) emits
the outdented brace for a kept guard, so a kept guard means accepting that
layout.

`match_same_arms` consolidation. Before (`tog-context/src/instruction_path.rs`):

```rust
match self {
    Self::WorkingDirectoryUnavailable(source) => Some(source),
    Self::UnreadableInstructionFile { source, .. }
    | Self::InstructionFileLoad { source, .. } => Some(source),
    Self::HomeDirectoryUnavailable => None,
}
```

After:

```rust
match self {
    Self::WorkingDirectoryUnavailable(source)
    | Self::UnreadableInstructionFile { source, .. }
    | Self::InstructionFileLoad { source, .. } => Some(source),
    Self::HomeDirectoryUnavailable => None,
}
```

`if_not_else`. Before (`tog-driver-gemini-interactions/src/sse.rs:97`, mirrored in
`tog-driver-openrouter-responses/src/sse.rs` and `tog-driver-openai/src/openai.rs`):

```rust
if !self.data_lines.is_empty() {
    self.events.push_back(ServerSentEvent {
        name: self.event_name.take(),
        data: self.data_lines.join("\n"),
    });
    self.data_lines.clear();
} else {
    self.event_name = None;
}
```

After (the lint's machine-applicable flip):

```rust
if self.data_lines.is_empty() {
    self.event_name = None;
} else {
    self.events.push_back(ServerSentEvent {
        name: self.event_name.take(),
        data: self.data_lines.join("\n"),
    });
    self.data_lines.clear();
}
```

`similar_names`. Before (`staged_asset.rs`):

```rust
pub(super) fn publish(self, assets_directory: &Path) -> Result<(), AssetStoreError> {
    let asset_directory = assets_directory.join(self.asset_id.to_string());
```

After: rename `assets_directory` to `directory` or `assets_root`, keeping one
non-confusable name per scope.

Long-function extraction (advisory, follows the existing responsibility
rules). `invoke` and `execute` are already split into helpers; the remaining
large functions should be reviewed with responsibilities in mind, not split
mechanically.

## Undesirable incentives

- `too_many_lines` and `excessive_nesting` encourage splitting a function
  into small helpers even when no responsibility boundary exists. tog's
  principles say the smallest change that keeps responsibilities right wins.
  Fix violations only when the split creates a named concept or removes
  knowledge. Otherwise leave the function and accept the advisory report.
- `match_same_arms` suggests merging arms whose identical bodies are
  deliberate documentation. Silence it with a reason, not by merging.
- `cognitive_complexity` as a gate would push artificial early returns and
  else-branch flips. Do not adopt it as a number.
- Threshold lints in `clippy::all` become hard errors once configured. Adopt
  them by fixing violations first, not by weakening `all`.
- Shorter code is not the goal. Verify each suggested change preserves
  readability; if the before is clearer, keep it and allow the lint locally.

## Agent-assisted review

Add a focused readability review step to the change workflow, separate from
the deterministic gate. It runs after tests and lints pass and covers:

- Whether code reads naturally from top to bottom.
- Whether responsibilities are apparent from names and structure.
- Whether names communicate intent.
- Whether implementation details obscure the conceptual model.
- Whether a simpler expression of the same behavior exists.
- Whether guards belong inside match-arm bodies rather than outside where the
  pattern plus guard exceeds the width.

This review belongs in the PR description or as an explicit agent step, not in
the build command. It uses the same judgment the mechanical checks cannot
provide.

## Proposed adoption plan

Phase 1, one change: enable `many_single_char_names`,
`fn_params_excessive_bools`, and `struct_excessive_bools` at `deny`. No code
fixes needed. Add their thresholds to `clippy.toml` if later needed.

Phase 2, one change: fix or allow the four `match_same_arms`, three
`if_not_else`, and two `similar_names` locations (production and test), then
deny those lints. This is a small, reviewable diff.

Phase 3, one change: restructure the five current outdented-brace sites so
each guarded arm reads with the condition inside the body. They are the
`ModelSpecificEvent` arm in `tog-cli/src/command_line.rs:290`, the Transport
arms in `tog-driver-openrouter-responses/src/openrouter_responses.rs:275`,
`tog-driver-gemini-interactions/src/gemini_interactions.rs:275`, and
`tog-driver-openrouter-completions/src/openrouter_completions.rs:470`, and the
usage-consistency arm in `tog-driver-gemini-interactions/src/gemini_interactions/usage.rs:35`.
This is the same restructure as the PR #68 example and directly addresses the
layout that rustfmt would otherwise emit.

Phase 4, advisory: add Lizard to the flake dev shell and document the report
command in the development standards. No gate change.

Phase 5, one change: split the five largest production functions
(`too_many_lines` at threshold 100) by responsibility, then enable
`too_many_lines` at 100. Keep the splits that create concepts; allow locally
where the function is legitimately linear.

Phase 6, later: reduce `excessive_nesting` from threshold 5 to 4 by extracting
named helpers out of the provider stream loops, then enable it. Each enabling
PR must also write or verify tests for extracted behavior.

Each phase keeps `cargo clippy --all-targets --all-features -- -D warnings`
green before and after. Apply the agent-assisted review to the refactoring
phases.

## Proposed changes to required validation and AGENTS.md

Add to the development standards:

- A guard-arm convention: move conditions into match-arm bodies when the
  pattern plus guard would exceed the width.
- A readability review step for agent-authored changes, covering the rubric
  above, run separately from the build gate.
- The advisory Lizard command and how to read its report.
- A note that `cognitive_complexity` is not enforced because Clippy documents
  it as unsuitable for measurement.

Update AGENTS.md Required Validation with the Phase 2 and later Clippy
enforcement lines, and the PR workflow instructions with the readability
review step. Keep `cargo fmt --check` unchanged.

The workspace `Cargo.toml` gains the chosen `[workspace.lints.clippy]` deny
entries and `clippy.toml` gains the thresholds, as each phase lands. No
production code changes are part of this proposal beyond the intentional
refactors in Phases 2, 3, 5, and 6.
