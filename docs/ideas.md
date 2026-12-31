# Ideas

## Conversation Providers

Evaluate additional providers and provider libraries beyond the current
OpenAI Responses, OpenRouter chat-completions, and OpenRouter Responses drivers,
following their established streaming, replay, error, and tool semantics.

## Command-Line Input

Consider standard input and file-based prompts when concrete automation workflows require them.

## Conversation State

Evaluate when the Phase 1 append-only conversation log needs concurrent append coordination, indexing, compaction, or migration to a database.

## External conversation events

Consider an `ExternalEvent` that records an occurrence in a conversation with
a name and a payload. For example, a report runner could post `report.ready`
with `{"report_id":"123"}`.

Let the conversation record what happened independently of how tog responds.
A handler could add an `Observation`, request a turn through an `Automation`,
do both, or take no action. Model drivers would only see the resulting inputs.

What if the agent already fetched the report? See the
[discussion of delivery and duplicate work](notes/2026-12-31-observations-and-external-events.md).
