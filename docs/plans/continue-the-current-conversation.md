# Continue the current conversation

**Status: implemented.** Terminal-level session continuity, bindings,
the `:conversation` and `:session` commands, and the `:log` default change are
implemented. Remaining work is noted in the open issues. The engine name
`ConversationSession` is unchanged.

Today, each `tog "…"` starts a conversation unless the caller supplies an ID.
This plan proposed that each terminal remember its current conversation.
Changing directories should change where tools run while preserving the discussion.

```sh
tog "How does the CLI select a driver?"
cd crates/tog-engine
tog "What happens after that driver returns?"
```

A second terminal starts with no selection, even in the same directory.
Its first prompt starts a separate conversation. The user can list recent
conversations and select the first terminal's conversation. Both terminals
then see the same history. Either can switch away independently.

## What persists

A **session key** identifies the source of an interaction. A binding maps
that typed key to a tog **session** with its own ID. The session remembers
the **conversation** currently selected, if any. The conversation owns its
history and remains available after the session ends.

Keep the key type explicit. For example, `unix-session:12345` identifies a
Unix session. A web session or Slack thread could use a different key type
later. Only the code that resolves a key needs to understand its origin.

On Linux, start with the Unix session ID so a wrapper such as `cargo run`
can share the terminal's selection. Numeric IDs can recur. Store the boot ID
and session leader's start time with the binding. Reuse the binding automatically
only when both values match.

Treat a recycled Unix session ID like a new one. Start a fresh tog session
with no current conversation. Keep the earlier tog session available so
the user can explicitly adopt it by its tog session ID. Adoption binds the
current terminal to that session, including its current selection. By
contrast, `tog :conversation use ID` changes only the conversation selected
in the terminal's existing session.

Each CLI invocation supplies its working directory, environment and available
tools. Selecting a conversation in another terminal leaves those inputs local
to that terminal. Keep credentials out of session storage. Record any context
shown to the model in the conversation so another session can resume it.

The application resolves the selection before it asks the engine to open
or create a conversation. The engine's existing `ConversationSession`
coordinates execution. It has no responsibility for terminal identity or
selection across invocations.

## Status of the proposed steps

1. **Resolve a session.** Done. Bindings live under `<data>/bindings/` and
   sessions under `<data>/sessions/`. Repeated invocations resolve the same
   session; a recycled Unix ID starts fresh; `tog :session adopt ID` restores
   an earlier session and its selection.
2. **Continue by default.** Done. The turn opens the selected conversation,
   creates and remembers one when none is selected, keeps
   `--conversation ID` as a one-turn override, and reports a missing
   selected conversation instead of starting over.
3. **Make selection visible and changeable.** Done. The commands below are
   implemented, including the two-terminal example and changing working
   directories affecting the next tool call.
4. **Align inspection and help.** Done. `tog :log` uses the session's current
   selection and reports when none exists. Explicit log IDs still work.
   CLI help and the README explain both defaults.

| Command | Effect |
| --- | --- |
| `tog :conversation current` | Show the selected ID or report no selection. |
| `tog :conversation list` | Show recent conversations across sessions, newest activity first. Mark the current one and show a short prompt excerpt. |
| `tog :conversation use ID` | Verify the conversation exists before changing this session's selection. |
| `tog :conversation new` | Clear this session's selection. The next default turn starts a conversation. |
| `tog :session current` | Show the session behind this terminal, for example to adopt it later. |
| `tog :session adopt ID` | Bind this terminal to an existing session, including its current selection. |

## Open issues

Scripts share the calling shell's Unix session, so they inherit its continuity
by default. The implementation keeps this behavior: session resolution never
depends on standard output, so piping or redirecting a response never changes
the conversation. `tog --conversation ID` overrides the selection for one turn,
and `tog :conversation new` clears the selection for the next default turn.
An explicit "start fresh" flag was not added; the commands already cover the
documented cases.

Revisit the engine name `ConversationSession` separately. Decide whether
to rename it to reflect its role in executing turns. `Session` now names
continuity across interactions. This plan leaves the engine API unchanged.

Sharing history raises a separate question about simultaneous turns.
This plan covers independent selections and sequential turns. It leaves
concurrent writes and additional key types (web sessions, Slack threads)
for later work.
