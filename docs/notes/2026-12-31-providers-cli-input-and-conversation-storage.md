# Earlier ideas about providers, CLI input, and conversation storage

On 2026-12-31 we collected these three ideas from the
[earlier list](https://github.com/mcyster/tog/blob/22c9aa8d8d6b0411bb2ab431016cd8ac997e3937/docs/ideas.md).
The wording reflects the project at the time each idea arose. Check the current
implementation before deciding whether to pursue any of them.

## Conversation Providers

Evaluate additional providers and provider libraries beyond the current
OpenAI Responses, OpenRouter chat-completions, and OpenRouter Responses drivers,
following their established streaming, replay, error, and tool semantics.

## Command-Line Input

Consider standard input and file-based prompts when concrete automation workflows require them.

## Conversation State

Evaluate when the Phase 1 append-only conversation log needs concurrent append coordination, indexing, compaction, or migration to a database.
