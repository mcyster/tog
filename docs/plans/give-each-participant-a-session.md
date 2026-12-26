# Give each participant a session

A developer and a reviewer can work in the same conversation. Each has
their own session. The developer can run tests while the reviewer can only
read files. Either can switch conversations without moving the other.

Start with one small, reviewable change. Use what we learn at each step to
decide how much of the next one we need.

## 1. Review the contracts, trait first

Start with `ConversationEventStore`. Read the trait and a caller together.
Can a reader tell what the store promises and what the caller must decide
without opening the file implementation?

Trace one example from [PR #56](https://github.com/mcyster/tog/pull/56).
Listing conversations requires finding stored conversations. Choosing the
first user message to help someone recognize a conversation is a separate
decision. A new store should be able to support that listing without knowing
which message makes a good label.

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
