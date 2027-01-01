# Give a remote agent temporary access to a conversation

A developer runs `tog-remote` in a working directory and pastes one URL into
ChatGPT. The agent opens the page, discovers what it can do, submits a request
and checks the result. Closing the local process ends access. The developer
can continue the conversation locally.

The agreed direction is two commands and a generic HTML client served by the
relay. The Python experiment demonstrated tool invocation through a form,
multiline JSON round trips and page state across chat turns. It used an SSH
tunnel and test tools. The WebSocket protocol, access policy and rollout below
are proposed. The first milestone repeats that experiment without SSH.

## What each side owns

- `tog-remote` is a foreground application on the developer's machine. It
  selects the conversation, chooses the tools to offer and authorizes each
  request. It uses the engine to run turns. It needs no inbound port or
  background service on the workstation.
- `tog-relay` serves one static client and pairs live connections in memory.
  It controls who may register a route and limits resource use. It has no
  conversation store, model credentials or knowledge of individual tools.
- The browser client connects, discovers tools and invokes them. It shows
  instructions, tool descriptions, a JSON request field, an Execute button
  and a JSON result. It renders remote content as text. Only the relay
  supplies executable client code.

A route identifies a live connection. A grant specifies what its holder may
do and for how long. Neither changes the terminal's current conversation.
See [sharing](decouple-sharing.md) for the distinction between a resource
and a grant, and [tool discovery](discover-tools.md) for call authorization.

## First connection

Start with an explicit relay so a developer knows which operator handles
their traffic. Decide later whether to default to the hosted service.

```console
$ tog-relay --listen 127.0.0.1:8473
```

On the workstation, after the relay is available through HTTPS:

```console
$ tog-remote --relay https://relay.tog.sh
https://relay.tog.sh/connect#<route>.<secret>
```

1. The remote opens an outbound WebSocket over TLS. For the private pilot,
   require a registration credential provisioned separately by the operator.
   The relay assigns a fresh, unpredictable route to this socket. Reject
   duplicate bindings. Print the URL only after registration succeeds.
2. The remote generates a fresh capability secret. The browser loads
   `/connect`, reads the fragment, clears it from the address bar and opens
   a second WebSocket to the same origin. Keep the secret in page memory.
   Test that the pasted link retains its fragment. Reopening the original
   link can restore access while the grant is live.
3. The relay forwards an attach request to the route owner. The remote
   checks the secret before exposing any tools. Allow one attached browser
   for the pilot. A failed attach cannot displace the active browser.
4. The browser requests discovery. The remote returns the permitted tool
   definitions and guidance. Reuse the tool definition vocabulary. Keep
   the list of remote operations separate from the tools a model may use
   inside a turn.
5. The browser sends a call such as
   `{"id":"7","name":"tog_echo","arguments":{"message":"hello"}}`.
   The remote returns the same request ID with a result or error. Agree on
   a protocol version at connection time and reject incompatible peers.
   Keep routing and connection errors distinct from tool errors.

The pilot trusts the relay operator. The fragment keeps the secret out of
the initial HTTP request, but the relay serves the JavaScript and can see
the attach message and traffic. Anyone with the link can exercise the grant.
Keep credentials and payloads out of logs, diagnostics and conversation
metadata. Run no third-party scripts. Validate browser origins, message
sizes and schemas. Bound connections, pending calls, queue sizes and rates.
Use heartbeat timeouts to reclaim dead routes. Set and display a finite
grant lifetime. The registration credential never goes to the browser.

## Deliver in independent steps

### 1. Prove the connection locally

Run both commands against loopback with test tools only. Test the broker
with two simultaneous routes. Verify that messages and replies stay on
the right route. Exercise invalid credentials, a wrong secret, a second
browser, expiry, a slow reader and abrupt disconnection. Reject stale
links after either process restarts. No durable queue or automatic replay.

Use the same HTML page for local and hosted tests. On a fresh page, discover
the tools, send multiline Unicode, retrieve the stored message by ID and
verify exact equality. Test a second chat turn and a new document. Measure
a complete changed request, including filling the field and reading the
result. Repeated clicks on unchanged input measure only part of that cost.

### 2. Prepare the public hosts in parallel

The operator can start this work before either binary exists. Keep the
machine configuration in the NixOS repository. The public contract is
two independent HTTPS origins on the same server.

- **DNS.** Check the current delegation and preserve existing records.
  Prepare the zone at ZoneEdit if needed. Point the apex `tog.sh` and
  `relay.tog.sh` at the public host. Change delegation at Porkbun only if
  necessary. Publish IPv6 only after testing it. Verify both names through
  authoritative and recursive DNS.
- **HTTPS.** Add separate Apache virtual hosts with ACME certificates.
  Serve a minimal project page at the apex and a temporary static response
  on the relay host. Verify redirects, certificate names, renewal setup
  and existing sites. Neither host should depend on the workstation tunnel.
- **Join the tracks.** Once the local test passes, package a pinned relay
  build. Run it as an unprivileged systemd service on loopback. Inject
  credentials at runtime outside the Nix store. Proxy the client and
  WebSocket upgrades through the relay virtual host. Align proxy idle
  timeouts with the heartbeat. Keep the backend port private.

Test through the public hostname with the SSH tunnel stopped. Verify both
WebSocket upgrades, a real round trip and route removal on Ctrl-C. Restart
the relay and check that the apex still works. Roll back by restoring the
static relay response and stopping the service. Retire the experimental
proxy separately after the hosted test succeeds.

### 3. Delegate one real request

Start with a fresh conversation and no privileged model tools. Expose
submission and progress for that conversation alone. A submit returns a
receipt promptly. A subsequent call uses that receipt to read progress and
the final outcome. Keep the engine's [turn boundaries](../architecture/conversation.md)
authoritative. A tool reply, assistant text or closed socket cannot establish
that the turn finished.

A browser disconnect releases its attachment. The local process can finish
accepted work and let a newly authorized browser check progress. If a reply
is lost, report the uncertain outcome and reconcile by request ID before
retrying. A repeated submission with the same ID and content must not start
another turn. Reject reuse with different content.

On Ctrl-C, revoke access first, request cancellation of active local work
and report the outcome locally. On loss of the relay connection, invalidate
the link and surface the state of any outstanding work. Never infer successful
cancellation from a transport failure.

The milestone is complete when ChatGPT can submit one bounded task from a
pasted URL, recover its outcome after reconnecting, and lose access when the
developer stops the command. Confirm that the conversation remains readable
locally. Review permissions and local approval before enabling shell access,
existing conversations or open registration on the public relay.
