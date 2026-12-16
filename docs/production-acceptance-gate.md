# Production acceptance gate

Strict feature freeze. Preserve existing functionality and user data. No automatic merge.

All rows start BLOCKED pending evidence from the exact candidate commit. PASS requires actual execution evidence; NOT APPLICABLE requires a technical justification. No stable release with FAIL or BLOCKED rows.

| ID | Area | Status | Evidence / commit |
|---|---|---|---|
| G1 | Protocol integration (FTP, FTPS, SFTP, WebDAV, S3 and cloud adapters) | BLOCKED | Pending |
| G2 | Local and remote file operations | BLOCKED | Pending |
| G3 | Transactional transfers | BLOCKED | Pending |
| G4 | Persistent transfer recovery | BLOCKED | Pending |
| G5 | Directory comparison and synchronization | BLOCKED | Pending |
| G6 | Site manager | BLOCKED | Pending |
| G7 | Authentication and credential storage | BLOCKED | Pending |
| G8 | Remote editing | BLOCKED | Pending |
| G9 | Preferences | BLOCKED | Pending |
| G10 | Data migration and rollback | BLOCKED | Pending |
| G11 | Desktop UI and localization | BLOCKED | Pending |
| G12 | Security and dependency audit | BLOCKED | Pending |
| G13 | Dead code and semantic clones | BLOCKED | Pending |
| G14 | Measured performance | BLOCKED | Pending |
| G15 | Windows native acceptance | BLOCKED | Pending |
| G16 | Linux native acceptance | BLOCKED | Pending |
| G17 | Signed update and recovery | BLOCKED | Pending |
| G18 | Latest-head CI | BLOCKED | Pending |
| G19 | Independent visual acceptance | BLOCKED | Pending |
| G20 | Marketing README with real screenshots | BLOCKED | Pending |
| G21 | Installer checksums, SBOM and release assets | BLOCKED | Pending |

Expand each area into individual UI/backend/protocol/platform acceptance cases before release. This baseline is not evidence of functional acceptance.
