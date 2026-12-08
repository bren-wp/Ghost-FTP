# Ghost FTP — Windows/Linux desktop feature matrix

**Legend:** SRC = implemented in reachable source, LIMITED = restricted or incomplete, TODO = unavailable, VERIFY = requires native/live acceptance. No statement here implies successful tests against every remote provider.

| Capability | Windows | Linux | Notes |
| --- | --- | --- | --- |
| Files, Sites, Transfers, Settings | SRC | SRC | Shared desktop workspace |
| FTP login, listing and file transfers | SRC | SRC | Plain FTP is unencrypted |
| Explicit FTPS | SRC | SRC | TLS certificate and channel identity mandatory |
| SFTP | SRC | SRC | SSH host-key pinning and prompt policy mandatory |
| Quick Connect and saved sites | SRC | SRC | Never persist temporary password silently |
| Folder operations, rename, delete, permissions | SRC backend-dependent | SRC backend-dependent | Confirm exact path and server permissions |
| Transfer queue/pause/retry | SRC | SRC | Cross-restart durable recovery requires independent acceptance |
| Sync, directory diff, duplicates, disk usage | SRC | SRC | Requires measured runtime UX and failure tests |
| SSH terminal and Agent | SRC | SRC | Remote command execution must be permission-gated |
| Cloud object storage and WebDAV | SRC adapter-specific | SRC adapter-specific | Real tenant/credentialed E2E pending |
| Drive, Dropbox, OneDrive and Box accounts | SRC adapter-specific | SRC adapter-specific | Token refresh/revoke/quota tests pending |
| Local credential protection | SRC OS vault | SRC Secret Service | Must test actual availability and migration |
| Automatic signed update | SRC when signed artifact exists | SRC when signed artifact exists | Reject unsigned/downgrade |
| Native packages | EXE portable/NSIS/MSI | Binary/AppImage/DEB/RPM | Signatures and install behavior vary |
| Functional, responsive and accessible UI | Test installed controls and scaling | Test installed controls and scaling | Real application behavior and accessibility are release requirements |

## Source ownership and acceptance

Windows/Linux: `ghostftp-desktop/src/` (UI), `ghostftp-desktop/src-tauri/` (Rust native transfer and secrets), `tools/` (Go compatibility tooling). CI and release governance: `.github/`, `updates/`, `version.json`.

To move a capability to accepted status: prove working code and UI path, malformed input and credential-safety tests, localhost or real provider protocol E2E, native install/launch, saved-data migration and independent reviewer evidence. Cross-platform sharing of branding never proves identical behavior.
