# Secrets

This document lists the credentials tog uses and how to configure them.

## ngrok

`tog-remote --ngrok` starts an ngrok tunnel to expose the local tools page.
ngrok needs an account and an authtoken only in this mode.

- `NGROK_AUTHTOKEN` is your ngrok authtoken. Create an account at
  <https://dashboard.ngrok.com> and copy the authtoken from
  <https://dashboard.ngrok.com/get-started/your-authtoken>.
- Export it in the shell that runs `tog-remote`:

  ```console
  export NGROK_AUTHTOKEN=...
  ```

- Or place it in ngrok's configuration file, normally
  `~/.config/ngrok/ngrok.yml`, as `authtoken: <token>`. tog-remote leaves
  ngrok's existing configuration available to the ngrok process.
- `NGROK_API_KEY` is unnecessary. tog-remote does not use it.

ngrok credentials are optional. Local operation without `--ngrok` needs no
credentials. See [Remote access](remote-access.md) for how tog-remote uses
ngrok.
