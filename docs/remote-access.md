# Remote access

`tog-remote` serves experimental tog tools over a local HTTP interface. It is
the first step toward working with a tog conversation from a remote assistant.

## Run the server locally

Build the binary, then start it:

```console
nix develop --command cargo build --release
tog-remote
```

The server binds to `127.0.0.1:8472` only. It prints a capability URL:

```console
Listening on 127.0.0.1:8472
Remote access enabled.

http://127.0.0.1:8472/<secret>/tools.html

Press Ctrl-C to stop.
```

Open the URL in a browser. The page lists the available tools and their input
schemas. It accepts a JSON tool invocation in the textarea and shows the JSON
result. An AI assistant can POST the same JSON to the relative `./tools`
endpoint on the page.

Choose another port with `--port`:

```console
tog-remote --port 9000
```

## Expose the server through ngrok

Install ngrok and provide your authtoken. See [Secrets](secrets.md). Start the
server with `--ngrok`:

```console
tog-remote --ngrok
```

tog-remote starts ngrok, waits for the tunnel to become ready, and prints the
public capability URL:

```console
Listening on 127.0.0.1:8472
Starting ngrok...
Remote access enabled.

https://<host>/<secret>/tools.html

Press Ctrl-C to stop.
```

Paste that URL into a remote assistant such as ChatGPT. The page and its
`./tools` endpoint work through the tunnel unchanged.

ngrok handles its own authentication through its existing configuration or the
`NGROK_AUTHTOKEN` environment variable. tog-remote never asks for ngrok
credentials. It terminates only the ngrok process it started, and only when
the server shuts down.

## Security model

- The server binds to loopback only.
- Every run generates a fresh random 256-bit capability secret. The secret is
  part of the URL, so the URL is the credential.
- Anyone who possesses the capability URL can invoke the exposed tools while
  the server runs.
- Every response disables caching with `Cache-Control: no-store` and does not
  leak the referring page with `Referrer-Policy: no-referrer`.
- Tool execution requires `Content-Type: application/json` and bounds request
  bodies.
- The server exposes the experimental tools only. It does not expose shell
  execution, filesystem access, or conversation operations.
- The server never logs the capability secret.

## Shutdown

Press Ctrl-C to stop the server. tog-remote terminates the ngrok process it
started and waits for it to finish. Closing the server makes the capability
URL stop working.

## Development environment

The default Nix development environment does not include ngrok, because its
license is unfree. Enter the remote environment to use `--ngrok`:

```console
NIXPKGS_ALLOW_UNFREE=1 nix develop --impure .#remote
```
