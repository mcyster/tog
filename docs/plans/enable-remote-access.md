# Give a remote agent temporary access to a conversation

A developer runs `tog-remote` in a working directory and pastes one URL into
ChatGPT. The agent opens the page, discovers what it can do, submits a request
and checks the result. Closing the local process ends access. The developer
can continue the conversation locally.

The agreed direction is a standalone application with optional forwarding.
The Python experiment demonstrated form-based tool invocation, multiline
JSON round trips and page state across chat turns. It used an SSH tunnel
and test tools. The following protocol and rollout are proposed.

## Run the same application locally or through a relay

```console
$ tog-remote
http://127.0.0.1:<port>/connect#<secret>

$ tog-remote --relay https://relay.tog.sh
https://relay.tog.sh/<route>/connect#<secret>
```

- `tog-remote` serves the HTML, JavaScript and HTTP API. It selects the
  conversation, describes the available tools, checks each call and uses
  the engine to run turns. By default it listens only on loopback. A local
  desktop agent can work without DNS, a relay account or a daemon.
- The browser loads the client that ships with that version of `tog-remote`.
  It discovers tools and guidance, accepts a JSON request, and shows the
  result as text. Relative URLs keep calls under the same route. Reuse the
  tool definition vocabulary. Keep remote operations separate from the
  tools a model may use inside a turn.
- `tog-relay` forwards HTTP requests and responses over an outbound WebSocket
  from the workstation. It maps a route to a live connection in memory.
  Only changes to the forwarding protocol require compatibility work in the
  relay. A new page or tool can ship with `tog-remote` alone.

A route identifies a live connection. A grant specifies what its holder may
do and for how long. Neither changes the terminal's current conversation.
See [sharing](decouple-sharing.md) for the distinction between a resource
and a grant, and [tool discovery](discover-tools.md) for call authorization.

## Keep relay.tog.sh private from the first deployment

Only the operator may publish a route. The person or agent receiving a link
can use the granted operations without acquiring the right to publish.
Use two independent credentials.

1. **Registration.** Provision one random operator credential on the
   workstation and relay through protected runtime files. Bind it to the
   configured relay origin. Send it in the authorization header on the
   registration handshake over TLS. Never send it to a browser or follow a
   redirect with it. Refuse to start the hosted relay without a credential.
   Reject missing or invalid credentials before allocating a route.
2. **Application access.** Generate a fresh secret for each run of
   `tog-remote`. The page reads it from the fragment, clears the fragment
   and keeps the secret in memory. Send it in an authorization header on
   same-origin API requests. The remote checks it before discovery and
   every invocation, including local calls. Without it the page exposes
   only the generic form. Give the grant a visible expiry and revoke it
   when the process stops.

The relay assigns an unpredictable route after registration. Print the
remote URL only after acknowledgement. Accept one active route for the
pilot and reject replacement. Forward only the application's allowed HTTP
methods and relative paths on that socket. Reject arbitrary destinations,
CONNECT, route enumeration and unknown routes. Keep the registration
endpoint separate from forwarded traffic. The local process dispatches
requests directly to its application handlers.

The operator is trusted with the traffic and the served code. TLS ends at
the public host. Keep secrets, authorization headers and bodies out of
logs, diagnostics and conversation metadata. Bound connection counts,
message sizes, queues and request rates. Validate the expected host and
browser origin. Detect dead connections with heartbeats. Remove the route
on disconnect and fail pending requests without replay. To revoke the
operator credential, stop the relay, rotate the credential and restart
with no routes.

## Deliver in independent steps

### 1. Prove the connection locally

Start with `tog-remote` alone and test tools only. Then run a loopback
relay and repeat the same browser tests through it. Correlate requests and
responses by ID and reject incompatible forwarding versions. Verify that
the pasted link retains its fragment. Test absent and wrong credentials,
a browser secret presented for registration, duplicate registration,
expiry, a slow reader and abrupt disconnect. Verify that restarting either
process leaves old relay links unusable.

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
  credentials at runtime outside the Nix store. Proxy HTTP and the
  registration WebSocket through the relay virtual host. Align proxy idle
  timeouts with the heartbeat. Keep the backend port private.

Before enabling forwarding, test that registration fails without the
operator credential, even on a fresh deployment. Keep the static response
until this passes. Repeat the denial test through Apache. With the SSH
tunnel stopped, register from the workstation, load the forwarded page,
verify an echo round trip and confirm route removal on Ctrl-C. Restart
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

Closing the page leaves the grant live. The local process can finish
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
locally. Review permissions and local approval before enabling shell access
or existing conversations.

## Future directions

Consider SSH forwarding as an alternative way to reach the standalone
application. General-purpose tunnels and forwarding arbitrary services
are outside this pilot. Keep public registration disabled. Before hosting
independent publishers, isolate their browser origins. Paths on one host
share an origin, so one publisher's JavaScript could affect another.
Per-route subdomains with wildcard DNS and TLS are one option to evaluate.
