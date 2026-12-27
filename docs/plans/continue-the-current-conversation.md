# Continue the current conversation

Today, each `tog "…"` starts a conversation unless the caller supplies an ID.
This plan proposes that each terminal remember its current conversation.
Changing directories should change where tools run while preserving the discussion.

> **Implementation state.** The lightweight session model implements steps 1-4
> below without sessions having their own identity, adoption, sharing, or
> discovery. Each session is a `tog_session::Session` keyed by a
> `tog_session::SessionKey`, a trait the surface implements. The CLI provides
> `UnixSessionKey`, which identifies a Unix session by its session identifier,
> boot identifier, and session leader's start time. `SessionId`, adoption, and
> binding history remain open. See the follow-up at the end.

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

## Proposed steps

1. **Resolve a session.** Store bindings and sessions separately under the
   tog data directory. Verify that repeated invocations find the same session
   while a recycled Unix ID starts fresh. Verify that explicit adoption
   restores the earlier session and its selection across invocations.
2. **Continue by default.** Open the selected conversation. If none is
   selected, create one on the first turn and remember it once it exists
   in storage. Keep `--conversation ID` as a one-turn override. Report a
   missing selected conversation instead of silently starting over.
3. **Make selection visible and changeable.** Add the commands below.
   Verify the two-terminal example, including a failed switch. Check that
   changing directories affects the next tool call.
4. **Align inspection and help.** Today, `tog :log` requires an explicit
   conversation ID. Make it use the current session selection and report
   when none exists. Keep explicit log IDs working. Update CLI help and
   examples to explain both.

| Proposed command | Effect |
| --- | --- |
| `tog :conversation current` | Show the selected ID or report no selection. |
| `tog :conversation list` | Show recent conversations across sessions, newest activity first. Mark the current one and show a short prompt excerpt. |
| `tog :conversation use ID` | Verify the conversation exists before changing this session's selection. |
| `tog :conversation new` | Clear this session's selection. The next default turn starts a conversation. |

## Open issues

Scripts can share a Unix session with the calling shell. Decide how scripts
opt into or out of continuity before changing the default. Preserve the
ability to pipe a response from an interactive invocation. Redirecting
standard output alone should never change the conversation.

Revisit the engine name `ConversationSession` separately. Decide whether
to rename it to reflect its role in executing turns. Reserve `Session` for
continuity across interactions. This plan leaves the engine API unchanged.

Sharing history raises a separate question about simultaneous turns.
This plan covers independent selections and sequential turns. It leaves
concurrent writes and additional key types for later work.

## Follow-up: conversation discovery

Conversations should eventually support titles, summaries, creation and last
activity timestamps, listing, searching, and resumption. Consider how
conversation metadata is derived, maintained, and queried without coupling the
conversation domain to a particular storage implementation. Discovery is
outside the lightweight session change, which only remembers the current
selection.
