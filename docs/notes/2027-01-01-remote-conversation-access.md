# Work with a local tog conversation from another agent

During a design review in ChatGPT, I want to ask a question like this.

> Find the conversation behind this pull request. What did we decide about
> cancellation? Ask the agent working on it to add a test for a second
> cancellation, then show me the result.

The useful part is being able to find the work, understand it and continue it
without copying context between applications. We explored a public relay to
make the first connection as easy as pasting a URL. We are setting that work
aside to try a local MCP server over standard input and output first.

## What to learn locally

A compatible desktop or command-line client could launch `tog-mcp` directly.
That takes one client setup. It needs no listening port, hosted account or
tunnel. It leaves access from a cloud-only client unresolved.

The first useful test is whether the conversation tools support a review
like the one above. A few questions matter more than the transport.

- Can the reviewer find recent work by project or subject and distinguish
  an active turn from a completed one? The
  [session plan](../plans/give-each-participant-a-session.md)
  separates conversation discovery from remembering a current selection.
- Can the reviewer read enough history to give useful feedback, then address
  the selected conversation without changing the terminal's selection?
- If a turn is running, does feedback steer it or wait for another turn?
  If a new conversation is needed, who selects its working directory and
  the tools it may use?
- Can the caller check progress, request cancellation and recover the outcome
  after a disconnect without submitting the same work twice? The engine's
  [turn boundaries](../architecture/conversation.md) determine completion.

These are candidate operations. The tools offered to the reviewer and the
tools available to a model inside a turn serve different purposes. For
example, asking for a test can cause local execution even if the reviewer
has no shell tool. The surface must [authorize each operation](../plans/discover-tools.md).

## What the browser experiment established

A Python test server ran on the workstation behind an SSH reverse tunnel
and an HTTPS proxy. ChatGPT's direct web fetcher could read a pasted page
but could not reliably follow its links or construct requests. We did not
establish why.

The cloud browser could use both WebMCP and an ordinary HTML form. The form
took a JSON tool name and arguments and displayed a JSON result. Both
clients sent multiline Unicode text, retrieved it by request ID and retained
the same page instance across a subsequent chat turn. The server exposed
test operations only. We did not run a tog turn through either interface.

Ten sequential local pings took about 20 seconds through WebMCP and 4 seconds
through the form. The form reused the same input. Changing the request took
a separate interaction before submission. These timings explain why the form
was worth exploring, but they do not predict the cost of a full review.
WebMCP also required a Chrome origin trial token in that browser.

## Why a private relay is a separate problem

The original goal was one command and one pasted URL for anyone trying tog.
A possible `tog-remote` would serve its own page and API on loopback.
An optional `tog-relay` would forward requests over a connection opened by
the workstation. Shipping the page with the remote would let the page and
tools evolve together. A route ID could stay internal.

The hard part is deciding who may reach whom. A private pilot could restrict
registration to one operator and issue a short-lived link for each run.
Anyone who receives that link could use it. Extending this scheme to
arbitrary publishers would let them distribute content under the tog domain.

A publisher can replace the client and approve every visitor. A fixed page
can prevent a publisher from serving arbitrary JavaScript, but even a fixed
conversation API carries arbitrary text. The concern is public distribution
through our domain. What a person sends between their own authenticated
endpoints is their business.

One alternative is a private rendezvous service. The relay independently
authenticates both endpoints and connects only those belonging to the same
account. A URL locates the service and grants no access by itself. This
leaves two questions. How does a cloud browser prove the user's identity
without burdensome setup? How do we isolate publisher-supplied pages from
one another and from the relay's sign-in credentials?

## What might make a tog.sh account worth paying for?

Imagine reviewing yesterday's work while the workstation is off. A hosted
copy could let me find the conversation and read why we chose a design.
Running the next test still requires an available machine with the right
workspace and permissions.

Keep local use independent of a tog.sh account. Document how to connect
a local MCP client, arrange private access and back up conversations with
the user's own infrastructure. An optional subscription could cover the
work of operating those services. Let people choose them independently.

- **Connect a machine.** Sign in from the workstation or generate a
  revocable credential in the account for a headless machine. That
  credential registers the machine with tog.sh. A remote client signs in
  separately to the same account. The user chooses which conversations
  and operations to expose. Connecting alone creates no hosted archive.
- **Back up selected conversations.** A user could opt in to storing
  conversation history and the assets needed to restore it. They could
  retrieve a local copy even after losing the original machine. A useful
  first test would be restoring a conversation on a second machine
  without repeating any of the work recorded in its history.
- **Find and continue work across devices.** With permission to index
  stored copies, the service could help a user find a decision across
  projects. Reading a saved copy, synchronizing edits between machines
  and authorizing a new turn are separate decisions. A backup alone need
  not solve concurrent editing.

Would people pay for managed connectivity alone, or is the lasting value
being able to recover and search their work? We can test those questions
separately. Both leave the user free to keep working locally if they stop
using the service.

## When to revisit connectivity

Revisit this when a local client can complete the review and someone needs
the same workflow from a cloud-only client. Compare the full first-use
experience with a platform-provided tunnel, an authenticated reverse proxy
or an existing SSH setup. A service that requires more setup than installing
the local integration loses its original advantage.

The project site at `tog.sh` can proceed independently. A working
`relay.tog.sh`, its DNS and TLS configuration, and a hosted registration
service are all deferred. Keep any eventual deployment details in the
host configuration repository.
