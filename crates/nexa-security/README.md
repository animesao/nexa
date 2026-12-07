# nexa-security

The trust layer. Nothing enters a profile without passing through this crate.

| Module | Responsibility |
|---|---|
| `hash` | SHA-256 digests in hex and SRI form; streaming file verification with a size cap. |
| `signing` | Ed25519 keys, signatures, key ids. Thin wrapper over `ed25519-dalek`; Nexa implements no cryptography. |
| `tuf` | The Update Framework metadata model and verification state machine (root → timestamp → snapshot → targets), with rollback, replay and expiry protection plus key rotation. |
| `archive` | Inspection of NAR/tar payloads before extraction: path traversal, absolute paths, symlink/hardlink escapes, device nodes, setuid bits, decompression bombs. |
| `policy` | Trust policy: which repository key sets are trusted, for which channels, with what maximum metadata age. |

Threat model and failure modes: `docs/security/threat-model.md`.
