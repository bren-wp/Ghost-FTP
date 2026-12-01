# Functional Option Matrix — initial targeted audit

Baseline: `722993682f7fadfe694adfb2f4a27e0eb453d578` (v0.99.95). Scope: session closure and reconnection. This is a partial inventory, not native acceptance. Static findings are distinct from execution evidence.

| Option | Frontend | IPC | Native implementation | Platform | Baseline | Candidate verification |
|---|---|---|---|---|---|---|
| Disconnect | connectionsStore.ts | disconnect | commands.rs → session/mod.rs | Windows/Linux | FAIL: duplicate IPC and success notification after rejection | check-session-disconnect.test.mjs; NOT RUN natively |
| Session health during disconnect | connectionsStore.ts / sessionHealthMonitoring.ts | checkSessionHealth | native session health command | Windows/Linux | FAIL: new probe may begin during teardown | check-session-disconnect.test.mjs; NOT RUN natively |
| Connect during disconnect | connectionsStore.ts | connect / connectEphemeral | commands.rs → session manager | Windows/Linux | PARTIAL: existing closing session can be focused instead of reopening | saved-profile regression test; ephemeral native test NOT RUN |
| File Manager, transfer queue, synchronization, editor, cloud, scheduler, settings, terminal and other controls | inventory pending | inventory pending | inventory pending | Windows/Linux | NOT RUN | full functional inventory and native E2E required |

The candidate preserves the existing local cleanup policy after IPC rejection, but does not claim that native closure succeeded. Native transport termination and OS-level behavior require independent integration evidence. No other functions are marked PASS.
