# Preview resource lifecycle hardening — v1.0.0 candidate

Source review found that both frontend and native per-session preview gate maps retained idle sessions, and native fetch permits were released before blocking decoding. Remote PNG previews were labeled with the original extension's MIME type, and thumbnail effects did not react to changed file metadata.

Changes: deterministic frontend idle cleanup, native idle gate pruning, global four-permit read/decode admission held through blocking decode, image decoder dimension/allocation limits, bounded stream append, correct PNG MIME, metadata-driven invalidation and bitmap cleanup on canvas draw failure. Existing previews remain opt-in for remote files. Native cache lifecycle and full process memory/CPU benchmarks remain open.

New frontend tests exercise 10,000 sequential session IDs, queued abort/double release and already-aborted acquisition. Native tests exercise gate retention and bounded stream append. IMPLEMENTED — VERIFICATION PENDING. No claim of whole-project audit completion or measured native performance improvement.
