# Security policy

## Supported versions

Sideband has not been released. Only the `main` branch is supported, and it may change
without notice. It has had no independent security audit.

## Reporting a vulnerability

Please do **not** open a public issue for a security problem. Report it privately through
GitHub: [Report a vulnerability](https://github.com/arturormk/sideband/security/advisories/new).

Include what you can of: the affected commit, the configuration involved, steps to
reproduce, and the impact you expect. You should get an acknowledgement within a week.
Fixes are made in private and disclosed in a security advisory once they are on `main`.

## The security model, briefly

- Sideband does no authentication. [LoginProxy](https://github.com/arturormk/loginproxy)
  does, and Sideband believes the user UUID it sends (D11). Sideband must therefore be
  reachable only by LoginProxy, on a Unix socket (see [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md)).
  A deployment where anything else can reach that socket is outside this policy.
- Everyone who can sign in reads the whole vault (D2): there are no per-channel permissions.
- Content from participants is untrusted. Markdown is rendered and sanitised on the server;
  pages run under a nonce CSP; attachments are served with a sandboxing CSP and a type
  policy (D12, [docs/spikes/04-browser-security.md](docs/spikes/04-browser-security.md)).
  A way around any of these is a vulnerability.
