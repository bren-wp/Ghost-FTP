# Preview resource lifecycle hardening — v1.0.0 candidate

Source review found that both frontend and native per-session preview gate maps retained idle sessions, and native fetch permits were released before blocking decoding. Remote PNG previews were labeled with the original extension's MIME type, and thumbnail effects did not react to changed file metadata.

Changes: deterministic frontend idle cleanup, native idle gate pruning, global four-permit read/decode admission held through blocking decode, image decoder dimension/allocation limits, bounded stream append, correct PNG MIME, metadata-driven invalidation and bitmap cleanup on canvas draw failure. Existing previews remain opt-in for remote files. Native cache lifecycle and full process memory/CPU benchmarks remain open.

New frontend tests exercise 10,000 sequential session IDs, queued abort/double release and already-aborted acquisition. Native tests exercise gate retention and bounded stream append. IMPLEMENTED — VERIFICATION PENDING. No claim of whole-project audit completion or measured native performance improvement.

## Cache durability follow-up

The five preceding preview regression tests passed on 2c3d524 (Quality run 47958256531). Cache insertion and LRU eviction now share a SQLite transaction, with budget checks and deterministic ties. Cache commits are serialized, failed index writes remove the newly written disposable cache file, eviction paths accept only generated hex keys, and cache reads and local preview reads have explicit byte limits. New tests cover rollback, cache key validation and oversized cache reads. IMPLEMENTED — VERIFICATION PENDING. Filesystem/SQLite crash atomicity and orphan reconciliation remain incomplete; no native benchmark or complete audit is claimed.

## Startup cache reconciliation

Transactional cache regression tests passed on f9b9ad5 (Quality run 47960453154). A bounded startup reconciliation now runs asynchronously, sharing a retryable once gate with preview admission. It removes missing or inconsistent index rows transactionally before removing orphan generated PNGs and UUID temporary files, retains valid recent rows within budget, and preserves unrelated files, symlinks and reparse points. It checks metadata sizes at startup; PNG signature is checked on cache access. New restart regression uses a real reopened SQLite database. IMPLEMENTED — VERIFICATION PENDING. No claim of power-loss testing, protection against hostile concurrent filesystem replacement, or full application benchmarks.
