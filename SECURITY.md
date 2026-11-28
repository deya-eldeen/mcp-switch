# Security policy

MCP Switch edits other applications' configuration files, launches local processes, stores credentials and can expose tools over a local HTTP gateway. We take reports about any of these seriously.

## Reporting a vulnerability

**Do not open a public issue.** Report privately through GitHub: open the repository's **Security** tab and choose **Report a vulnerability**. Include:

- the version and operating system
- what an attacker can do, and what they need first (local access, a malicious MCP server, a crafted config file, a web page in the user's browser, …)
- steps to reproduce, ideally with a minimal config or fixture

We aim to acknowledge reports within 3 working days and to agree on a fix and disclosure timeline with you. We credit reporters in the release notes unless you prefer otherwise.

## Supported versions

Security fixes go into the latest release. Please update before reporting.

## Security model

- **Trust boundaries.** The Rust side treats the webview as untrusted input: it re-renders every config change itself, resolves only the credentials a server owns, and validates paths for custom adapters and workspaces. Imported files and registry entries are untrusted; they are shown for review and never run or saved without confirmation.
- **Credentials** live in the OS credential store. The database only holds `secret://<server id>/…` references; values are resolved just before a server is started and are redacted from connection logs.
- **Gateway.** Binds to loopback only, requires a per-client bearer token (compared in constant time), rejects non-local `Host`/`Origin` headers, and applies each client's tool allowlist to both listing and calling tools. Tokens can be revoked at any time.
- **Local files.** Config writes are atomic and preceded by a backup. The data folder, database and backups are private to the current user on Unix.

## Scope

In scope, for example:

- writing outside the selected client config file, or losing user config without a backup
- secrets written to the database, logs, error messages or config files they weren't meant for
- the gateway accepting requests without a valid token, exposing tools outside a client's allowlist, or binding to a non-loopback address
- processes started by MCP Switch surviving after they should have been stopped
- update packages being installed without a valid signature

Out of scope:

- behavior of the MCP servers you choose to run; MCP Switch starts them with your privileges by design
- attacks that require an attacker to already control your user account
