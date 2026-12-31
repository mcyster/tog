# Keep ChatGPT conversations in tog

A project note might say why we chose an observation provider. Months later,
someone might ask which example made us reconsider an event-driven design.
The answer may be in a conversation that only the author can still find.

What if we could keep exploring ideas in ChatGPT and choose which conversations
to preserve in a local tog store? The author would control the copy that a note
cites, even if the original chat or its shared link disappears.

## A possible workflow

Imagine making this request while still in ChatGPT.

> Save this discussion in tog and reference the part about duplicate report
> delivery from the project note.

I would review the ChatGPT share preview and explicitly supply the link.
An MCP server could let ChatGPT ask tog on my machine to import that snapshot.
The same operation could be available from the command line.

Tog would return a stable local conversation ID and a short preview so I could
verify the capture before revoking the shared link. A separate action could
add a reference to the note. A note could cite several conversations, or just
a range of messages in one. It should explain the idea even to readers who
cannot open those references.

## What would we preserve?

Start with the visible messages in order, their authors, the source and the
capture time. Preserve code and distinguish missing content from an empty
message. A transcript tells us what the participants saw. It cannot establish
which model requests, tool calls or turn boundaries produced those messages.
Could tog reuse its conversation vocabulary for this limited history?

A citation should keep pointing to the same material if the author updates the
shared link, imports it again or continues the discussion in tog.

## Questions worth testing

- Can we reliably capture a long discussion, including code and attachments?
  How would the author spot a partial import?
- A personal shared link lets anyone with the link read the shared content.
  Could a private export serve the same purpose for sensitive discussions?
  Keep the share URL out of tracked project notes.
- How would ChatGPT reach and authenticate to a local MCP server? Could the
  author authorize a single import into a chosen store without exposing other
  conversations or granting general shell access?
