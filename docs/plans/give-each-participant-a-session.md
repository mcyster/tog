# Give each participant a session

A developer and a reviewer can work in the same conversation. Each has
their own session. The developer can run tests while the reviewer can only
read files. Either can switch conversations without moving the other.

Start with one small, reviewable change. Use what we learn at each step to
decide how much of the next one we need.

## 1. Review the contracts, trait first

**Implemented.** `ConversationStore` now exposes `get(id)` and
`append(id, after, events)`, returning the `Conversation` abstraction; positions
and schema versions are private storage concerns; `input_through` is an event
ID; and appends check an expected head and report a stale head as a conflict.
See [the conversation boundary](../architecture/conversation.md) for the
current `ConversationStore` contract. The original idea was to start from
`ConversationEventStore` and try a `ConversationStore` whose callers can read a
conversation and append events without knowing how the store numbers them:
a conversation exposes its ID and its events in commit order, and a caller can
rely on the order without knowing any position number.

Conversation discovery is intentionally out of scope for this step. The store
does not list or order conversations, and `:log` requires an explicit
conversation ID. Once sessions exist, `:log` will default to the current
conversation of the participant's session. Discovery, listing, and ordering
are deferred until we address those requirements explicitly.

Test the contract against two cases.

- **Competing writers.** Each append names the last event the caller
  observed. No ID means the caller expects an empty history. Check the
  head and commit the batch atomically. If two workers append after the
  same event, one commit succeeds and the other gets a conflict. The
  losing worker must reconsider its work against the new history.
- **Replaying a model request.** Use an event ID for `input_through` on
  both `TurnStart` and `ModelRequest`. If a request saw events through a
  tool declaration, stop there even after more events arrive. Bound the
  history before a driver filters it, since the driver might omit the
  declaration itself. Reject an unknown boundary. Older logs stored numeric
  boundaries; the accepted direction is to drop those prototypes rather than
  migrate them (the semantic schema is already a clean break).

The two IDs answer different questions. `after` protects a write against
a stale history. `input_through` records what the model could see.

Trace one example from [PR #56](https://github.com/mcyster/tog/pull/56).
Listing conversations requires finding stored conversations. Choosing the
first user message to help someone recognize a conversation is a separate
decision. We are not building listing or summary abstractions yet; discovery
and ordering belong to a later step, not to this store contract.

Make the trait easy to find from the crate interface. When reading an
implementation, make it clear which contract it fulfills before introducing
directory layout and file handling. Keep this first change independent of
session behavior.

Review the other crates for the same problem. Use the findings to choose
follow-up changes. Keep concrete types where they already express a clear
contract.

## 2. Define the environment

An environment determines which tools a participant can use. Today,
`Environment` locates tog’s data directory. Work through how a participant
gets a [toolset](load-tools-through-drivers.md) and decide where locating
stored data belongs. Start with tools. Later an environment may also make
a team available.

## 3. Define the session

A session gives one participant continuity across interactions. It brings
together an environment and the current conversation. A participant can
switch between conversations and return to an earlier one, or continue the
same conversation after an environment expires.

Use the developer and reviewer example to check the session API before
choosing how to persist it.

## 4. Introduce session keys

A key lets an interaction find a session. Start with repeated invocations
from one terminal. Explore how the same key can select a new session and
later return to the previous one while preserving the binding history.

## 5. Try it in the CLI

Use the [two-terminal example](continue-the-current-conversation.md) to
decide which defaults and commands feel natural. Leave the question of
what groups related conversations open.
