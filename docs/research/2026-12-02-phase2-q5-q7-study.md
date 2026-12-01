# Phase 2 Q5 and Q7: second study with Codex (2026-12-02)

- **Why.** After plan r3, the owner asked for more research and discussion on Q5 (keys) and Q7 (wire).
- **Method.**
  1. Claude measured the candidates locally while Codex (`gpt-6.2-astra`, reasoning effort max, read-only, web search) researched prior art.
  2. One round of discussion followed, on R1–R4.
- **Outcome.** Plan r4's Q5 and Q7 rows, and its "Changes in r4" table.
- **Experiment sources:** `2026-12-02-q5-q7-exp/`, a throwaway Cargo workspace outside the build. Run `cargo build --release` there, then `python3 run_ipc.py` and the `codec` and `scrypt_mem` binaries.
- **Verified, unverified, inferred:**
  - **Claude measured** the numbers in section 1, on this Mac.
  - **Codex's** claims about CCTV coverage, crate licences and features, and tungstenite 0.30.0's defaults are cited to primary sources, but Claude did not re-check them.
  - **Not measured:** 0.30.0's buffer profiles, the `bip39` binary cost, and the joint peak of a host and an unlock. P4 and P6 measure them.
- **Paths:** home-directory and scratch paths are redacted.

## 1. Claude's measurements

#### Setup

- **Machine:** this Mac, arm64, macOS 27.2.
- **Toolchain:** rustc 1.97.0, release profile as the repository's: `lto = "thin"`, `codegen-units = 1`, `strip = "debuginfo"`.
- **Sources:** a throwaway workspace in the session's scratch directory, outside the repository.

#### E1: binary size and dependency count

Each program uses `tokio` (current-thread), `ed25519-dalek` with `pkcs8`, and `serde_json`, plus the candidate. Each calls the candidate's code so it is linked. Crates are counted as distinct normal dependencies in `cargo tree`.

| Program | Binary (bytes) | Crates | Added over the base |
|---|---|---|---|
| base | 769,712 | 35 | — |
| + `age` 0.12.1 (scrypt encrypt and decrypt) | 1,357,040 | 149 | +587,328 bytes, +114 crates (among them `fluent*`, `i18n-embed*`, `rust-embed*`, `hpke`, `ml-kem`, `p256`, `sha3`, `aes-gcm`, `toml`, `walkdir`, `parking_lot`) |
| + `scrypt`, `hkdf`, `hmac`, `sha2` and `chacha20poly1305` (age's primitives only) | 790,240 | 50 | +20,528 bytes, +15 crates |
| + `tokio-tungstenite` 0.28 (`handshake` only) | 1,016,832 | 56 | +247,120 bytes, +21 crates (`tungstenite`, `http`, `httparse`, `sha1`, `futures-util`, `rand`, `data-encoding`, …) |

#### E2: scrypt with age's `r = 8`, `p = 1`

| `logN` | Time | Peak RSS |
|---|---|---|
| 15 | 39 ms | 35.6 MB |
| 16 | 81 ms | 69.1 MB |
| 17 | 166 ms | 136.2 MB |
| 18 | 339 ms | 270.5 MB |

#### E3: an echo server over a Unix socket, current-thread tokio

**Idle memory per connection,** measured on the server, with 500 connections each after one exchange:

| Transport | Server RSS (KB) | Bytes per connection |
|---|---|---|
| length-prefixed | 2,144 → 3,232 | 2,228 |
| WebSocket, default config | 2,144 → 67,808 | 134,480 (the 128 KiB read buffer) |
| WebSocket, `read_buffer_size = 4096`, `write_buffer_size = 0` | 2,144 → 5,552 | 6,980 |

**Round trip,** one client, sequential, text messages:

| Transport | Message | Count | p50 | p99 | max |
|---|---|---|---|---|---|
| length-prefixed | 200 B | 20,000 | 4.2 µs | 9.2 µs | 34.8 µs |
| WebSocket | 200 B | 20,000 | 6.6 µs | 14.9 µs | 53.6 µs |
| length-prefixed | 1,398,300 B | 200 | 1.66 ms | 1.89 ms | 2.01 ms |
| WebSocket | 1,398,300 B | 200 | 4.69 ms | 6.22 ms | 6.35 ms |

For WebSocket, client-to-server masking and the UTF-8 check on text messages are included (inferred as the main cost).

**Unix socket path limit:** a path in the session scratch directory (about 110 bytes) failed with "path must be shorter than SUN_LEN". macOS allows 104 bytes. P6's runtime directory must keep socket paths short.

#### E4: a largest op frame (1,048,644 bytes), mean over 50 iterations

| Encoding | Size | Encode and decode |
|---|---|---|
| JSON envelope, frame in base64 | 1,398,268 bytes | 0.94 ms |
| Binary message: a length-prefixed JSON header, then raw bytes | about 1,048,724 bytes | 0.03 ms |

## 2. Codex's report (verbatim)

#### Q5 — Keys

**Recommendation (inferred).** Keep the repository root in a passphrase-encrypted age v1 file on the owner’s machine. Use `age = 0.12.1` in the owner CLI, write at `logN=17`, and unlock once per grant or revocation command. Keep the unattended device key in an owner-only Ed25519 PKCS#8 file. The most valuable change to r3 is a **tested recovery format** that an owner can restore with independent tools, including after losing the original machine. [Plan r3 at `d84ca5a16`](~/gitclone/Deve-Notebook/docs/work/2.md:94) · [Rules v1 limits](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:166)

##### How small can the age implementation be?

A reader and writer restricted to **one scrypt stanza, one fixed-size root payload, binary age, and one authenticated final chunk** is plausibly **200–350 lines of production Rust** over RustCrypto, excluding tests, file handling and CLI integration (inferred). That is an engineering estimate. For scale, the pinned upstream scrypt module alone is 278 source lines, including documentation and work-factor calibration. The compiled-size saving is **unverified**. [Upstream scrypt module](https://github.com/str4d/rage/blob/v0.12.1/age/src/native/scrypt.rs) · [age specification](https://c2sp.org/age)

The fixed payload makes a real simplification possible. The reader can require exactly one short final chunk followed by EOF. It still has to enforce canonical stanza syntax, reject mixed recipients, cap the work factor before the file-requested derivation, verify the HMAC over the original header bytes through `---`, and authenticate the final chunk before exposing the seed. The writer needs independent fresh randomness for the file key, scrypt salt and payload nonce. The **repository descriptor nonce**, by contrast, must survive every re-encryption. [age format](https://c2sp.org/age) · [B5 repository descriptor](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:300)

**CCTV covers all three areas in the question.** The Rust 0.12.1 harness lists 25 scrypt cases, eight header-HMAC cases and 28 STREAM cases, including missing, duplicated, full and illegally empty final chunks. There are two important limits. Some MAC and STREAM fixtures use X25519, so a scrypt-only reader that skips those files has skipped the check it needs. Exercise the lower layer with the supplied file key or construct equivalent scrypt fixtures. CCTV also explicitly excludes end-to-end testing of randomized encryption. An independent Go reader for files our writer produces, malformed-input fuzzing, and allocation-limit tests would still be necessary for an in-house implementation (inferred). [CCTV methodology](https://github.com/C2SP/CCTV/tree/main/age) · [Pinned Rust test list](https://github.com/str4d/rage/blob/v0.12.1/age/tests/testkit.rs) · [Final-chunk fixture](https://github.com/C2SP/CCTV/blob/main/age/internal/tests/stream_last_chunk_empty.go)

**Use upstream for Phase 2 (inferred).** Its default feature set is already empty. Omitting `plugin`, `ssh`, `armor`, `async` and `cli-common` helps, but `i18n-embed`, `i18n-embed-fl`, `rust-embed`, `hpke`, `ml-kem`, `p256` and `sha3` remain mandatory. There is no scrypt-only switch. The pre-1.0 API and build cost are real. Owning the only writer for an irreplaceable root carries the greater correctness cost. An independent audit of this exact crate version and path is **unverified**. [Pinned manifest](https://github.com/str4d/rage/blob/v0.12.1/age/Cargo.toml) · [Feature list](https://docs.rs/crate/age/0.12.1/features)

Keep the default read cap at 17. Allow 18 explicitly on a sufficiently provisioned owner machine. With age’s `r=8, p=1`, the main scrypt array costs **128 MiB** or **256 MiB** respectively. B6 actually measured **412,643,328 bytes** peak. Its **600,000,000-byte** figure was the host gate. At that gate, factor 17 leaves only **33,782,272 bytes** of the 768,000,000-byte cgroup for everything beyond the host and KDF array. P4 should serialize co-located unlocks and measure the combined cgroup peak. Also correct the interoperability wording: Go `age -p` writes 18, while the Go API and official `batchpass` plugin can select 17. Rust’s constructors perform a small calibration, so the test should assert refusal **before the file-selected KDF runs**. [B6 measurement](~/gitclone/Deve-Notebook/docs/work/1b-b6.md:305) · [Go scrypt source](https://github.com/FiloSottile/age/blob/v1.3.2/scrypt.go) · [Go batchpass](https://github.com/FiloSottile/age/blob/v1.3.2/cmd/age-plugin-batchpass/plugin-batchpass.go) · [Rust cap and calibration](https://github.com/str4d/rage/blob/v0.12.1/age/src/native/scrypt.rs)

##### Hardware, paper and custody

**Hardware migration needs no plugin code in Deve.** External `age` or `rage` can decrypt the existing file and re-encrypt the same payload to a Secure Enclave or YubiKey recipient. To *use* the resulting file for a grant, something must invoke the hardware identity. That can be an explicitly selected external helper feeding the owner CLI through a private pipe, or a later plugin-capable backend. A scrypt-only CLI cannot open that file directly. The hardware protects unwrapping. The Ed25519 seed still reaches the signing process, and an earlier backup still grants full root authority. Keep a separate recovery copy because age requires scrypt to be the sole stanza in its file. The Phase 2 cost is a documented payload and a tested owner-only import path (inferred). [Secure Enclave plugin](https://github.com/remko/age-plugin-se) · [YubiKey plugin](https://github.com/str4d/age-plugin-yubikey) · [age recipient rules](https://c2sp.org/age#the-scrypt-recipient-type)

**Make paper an optional, independently restorable complement (inferred).** Keep the encrypted file as the primary backup and store its passphrase separately. For a paper seed backup, print a format/version label, **24 BIP-39 words encoding the original 32 seed bytes**, the public 16-byte descriptor nonce as 32 hex digits, and the trusted `RepoId`. Restore the mnemonic’s original entropy. The BIP-39 wallet derivation produces a different 64-byte value. One standard BIP-39 phrase cannot hold all 48 bytes. Have the owner re-enter the card and verify the derived public key and pinned repository before relying on it. Anyone who copies a complete card can exercise the root. [BIP-39](https://bips.dev/39/) · [B5 binding and pinning](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:302)

SLIP-39 is worthwhile for an owner who wants a quorum, such as two of three custodians. Sharing the 32-byte seed gives **33 words per share**, with the public nonce recorded separately. Sharing all 48 bytes gives **46 words per share** by the specification, but implementations are required to support only 128- and 256-bit secrets. The longer form sacrifices recovery-tool compatibility for a public nonce. For a single owner, keeping enough shares available adds a failure mode. [SLIP-39 share format and required lengths](https://github.com/satoshilabs/slips/blob/master/slip-0039.md)

Prior art favors giving paper a precise role. Keybase issues a paper credential as another device. Signal’s 64-character recovery key unlocks an encrypted archive. The 1Password Emergency Kit records account details and the Secret Key, with space for the password. Bitwarden’s two-step recovery code still requires the master password. Minisign is the closest signing-key precedent here: its default stores the secret key in an encrypted file. [Keybase](https://book.keybase.io/account#adding-paper-keys) · [Signal](https://support.signal.org/hc/en-us/articles/9708267671322-Signal-Secure-Backups) · [1Password](https://support.1password.com/emergency-kit/) · [Bitwarden](https://bitwarden.com/help/two-step-recovery-code/) · [Minisign](https://jedisct1.github.io/minisign/)

**Keep the root on the owner side, outside the host’s data volume (inferred).** Rare governance operations make one passphrase prompt per command reasonable across macOS, Linux and headless Docker. macOS Keychain with user presence is a good later active store, backed by the portable age file. Linux Secret Service runs in a login session and may prompt to unlock a collection. Its API gives no portable guarantee of fresh user presence for each signature. A restored seed also cannot prove that an enrolment record is current. Phase 2 local grants use `enrolment=None`. Once remote enrolment exists, every approver must use the same serialized issuance record and pause approvals if its completeness is uncertain. [Apple user presence](https://developer.apple.com/documentation/security/secaccesscontrolcreateflags/userpresence) · [Secret Service](https://specifications.freedesktop.org/secret-service/latest/ch01.html) · [ADR 0024 issuance and restore rules](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:131)

**Keep the device key usable after an unattended restart (inferred).** Create its PKCS#8 file exclusively at `0600` in a private directory on persistent storage. Give `KeyStore` operations for obtaining the public key and signing the exact domain-tagged message. This leaves room for a non-exportable backend. Syncthing keeps its ECDSA device identity in `cert.pem` and `key.pem`. Tailscale persists `tailscaled.state` and makes TPM-backed state encryption opt-in on Linux and Windows from 1.92.5. SSH and GPG agents illustrate the signing interface and optional confirmation or caching, but an interactive login agent is a poor dependency for a Docker host. [RFC 8410](https://www.rfc-editor.org/rfc/rfc8410.html#section-7) · [Syncthing files](https://docs.syncthing.net/users/config.html) · [Tailscale state protection](https://tailscale.com/docs/features/secure-node-state-storage) · [OpenSSH agent](https://man.openbsd.org/ssh-agent) · [GPG agent](https://www.gnupg.org/documentation/manuals/gnupg/Agent-Options.html)

Test hardware against **the largest B5 message**. Apple’s documented Secure Enclave P-256 signing API produces a different signature algorithm. One published hardware run on YubiKey 5.7.4 with `ykcs11` 2.7.3 signed four bytes and refused a multi-kilobyte pure-Ed25519 input. B5 requires signing `TAG_OP_SIG ‖ body`, so prehashing to fit the device changes the signature contract. Keep the Phase 6 desktop keychain and Phase 8 Android capability gates. Android advertises Curve25519 hardware support at feature version 200. This matters because a stolen device key can still sign on old parents under rules v1. [B5 signing and verification](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:124) · [Apple Secure Enclave](https://developer.apple.com/documentation/cryptokit/secureenclave/p256) · [YubiKey hardware report](https://github.com/CIRISAI/CIRISVerify/issues/113) · [Android capability](https://developer.android.com/reference/android/content/pm/PackageManager#FEATURE_HARDWARE_KEYSTORE)

**Q5/P4 plan edit (inferred).** Publish the versioned seed-and-descriptor payload. Test Rust→Go at 17, Go→Rust at 18 with explicit opt-in, wrong passphrase and authentication damage under one unlock code, malformed header, excessive work, and restore against an independently trusted pin. Add a paper restore drill and a headless restart with the original device identity. Record stripped binary growth and joint host-plus-unlock memory. [P4 acceptance baseline](~/gitclone/Deve-Notebook/docs/work/2.md:261)

#### Q7 — Wire

**Recommendation (inferred).** Keep one WebSocket session implementation over a Unix socket locally and WSS remotely. For Phase 2, use **one JSON text object per message**, with lowercase hex IDs, base64 signed frames, and a single-object JSON-RPC 2.0 profile. Require `deve.v1` at Upgrade. The substantive additions to r3 are separate call and write identities, resumable subscriptions with byte-based flow control, and a host-wide memory budget. [ADR 0024 decisions 2–3](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:58)

##### Encoding and prior art

I counted the committed B5 fixtures using `u32 body_len ‖ body ‖ signature` and standard base64. These are exact field sizes, before the enclosing JSON or WebSocket headers. [B5 framing](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:119) · [Signed fixtures](~/gitclone/Deve-Notebook/docs/research/2026-11-24-b5-vectors/vectors.json:112)

| Signed frame | Raw bytes | Base64 bytes | Extra bytes |
|---|---:|---:|---:|
| `g1` grant | 344 | 460 | 116 |
| `g4` enrolment grant | 337 | 452 | 115 |
| Largest legal v1 frame | 1,048,644 | 1,398,192 | 349,548 |

Ordinary Phase 2 edits are commands signed by the host. They pay no base64 tax on an op frame. JSON also lets an operator inspect a grant failure or lost-reply retry with standard WebSocket tools. Bulk signed traffic changes the economics. At the maximum, retaining the base64 and decoded bytes together takes **2,446,836 bytes** before parser overhead. CBOR and MessagePack both represent that frame with a five-byte byte-string prefix. A serde comparison must select native bytes explicitly, since an ordinary `Vec<u8>` can serialize as a sequence of integers. **One binary CBOR envelope is my fallback** (inferred). Separate JSON control and binary attachments require additional rules for pairing, interleaving, cancellation and reconnects. [CBOR](https://www.rfc-editor.org/rfc/rfc8949.html#section-3) · [MessagePack binary format](https://github.com/msgpack/msgpack/blob/master/spec.md#bin-format-family) · [Serde byte handling](https://docs.rs/serde_bytes/latest/serde_bytes/)

Automerge Repo sends CBOR over WebSocket, y-websocket sends binary updates, Zed sends compressed protobuf envelopes, and Figma developed Kiwi for multiplayer. Browser binary support is established. Matrix uses JSON for its client-server baseline, and LSP and MCP use JSON-RPC. Linear’s published delta design supports ordered resume and late payload loading. Its exact WebSocket encoding is **unverified** here. [Automerge adapter](https://github.com/automerge/automerge-repo/blob/main/packages/automerge-repo-network-websocket/src/WebSocketClientAdapter.ts) · [y-websocket](https://github.com/yjs/y-websocket/blob/master/src/y-websocket.js) · [Zed RPC](https://github.com/zed-industries/zed/blob/main/crates/rpc/src/message_stream.rs) · [Figma’s format designer](https://www.madebyevan.com/figma/) · [Matrix](https://spec.matrix.org/latest/client-server-api/#api-standards) · [LSP](https://github.com/microsoft/language-server-protocol/blob/gh-pages/_specifications/lsp/3.17/specification.md) · [MCP](https://modelcontextprotocol.io/specification/2026-07-28/basic) · [Linear](https://linear.app/now/rebuilding-delta-sync-read-path)

The MessagePack JavaScript maintainers measured **340,060 JSON decodes/s** including UTF-8 buffer conversion and **280,400 MessagePack decodes/s** with their standard decoder on Node 22.13.1. That result is specific to their object workload. For Deve, measure small commands and large signed frames separately. Phase 7 can consume either representation regardless of the O2 client choice. [Upstream benchmark](https://github.com/msgpack/msgpack-javascript#benchmark) · [Browser WebSocket types](https://websockets.spec.whatwg.org/)

##### Session, transport and limits

**S2 message contract (inferred).**

- **Negotiate before writes.** Require the client to offer and the server to echo `Sec-WebSocket-Protocol: deve.v1`. Reject a missing or incompatible selection. A subsequent `hello` exchanges capabilities and limits. The subprotocol names the wire major version independently of Op rules v1. [RFC 6455](https://www.rfc-editor.org/rfc/rfc6455.html#section-4.2.2)
- **Separate correlation from settlement.** Use `jsonrpc`, a connection-scoped string `id`, `method` and `params`. A response echoes `id` with exactly one of `result` or `error`. Server events are notifications carrying subscription ID and cursor. Durable writes carry their own request ID and canonical digest across reconnects. Return committed, waiting or rejected receipts as domain results. Preserve stable Deve error codes in structured error data. Phase 4 maps the typed catalog to MCP tools. A custom envelope would need to specify these same correlation rules. [JSON-RPC 2.0](https://www.jsonrpc.org/specification) · [S2 persistent interface](~/gitclone/Deve-Notebook/docs/work/2.md:197)
- **Bound incomplete work.** Multipart writes carry the durable ID, digest and part index. Bound encoded bytes, decoded bytes, part count and assembly time. Discard interrupted assemblies. Verify the complete typed digest, then submit the whole request for atomic settlement. Retry with the original write identity.
- **Let subscribers signal progress.** Use a bounded byte window replenished as the client applies events. Keep the last applied cursor, pause delivery at the window, and resume or resnapshot on expiry. Assemble one size-limited snapshot and publish it with its Frontier. Release database read transactions before waiting on a socket. Browser `bufferedAmount` measures outbound queued bytes. It cannot tell a server whether the browser has applied an incoming event. [WebSocket standard](https://websockets.spec.whatwg.org/#dom-websocket-bufferedamount) · [ADR subscription contract](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:69)

**Keep WebSocket on the Unix socket (inferred).** ADR 0024 permits different local framing. Sharing WebSocket also shares close handling, fragmentation, limits and the client session with Android over WSS. Length-prefixing saves the local Upgrade and adds a second framing implementation. Tonic supports Unix sockets and HTTP/2 offers per-stream flow control, valuable for independent high-volume streams. Adopting it locally adds a transport stack alongside the required remote WebSocket. Tokio’s Windows named-pipe client and server satisfy the handshake’s `AsyncRead + AsyncWrite + Unpin` bounds. Use duplex byte mode and an explicit user DACL in Phase 6b. Runtime acceptance on Windows is **unverified**. [Tokio-Tungstenite handshake](https://github.com/snapview/tokio-tungstenite/blob/v0.30.0/src/lib.rs) · [Tokio named pipes](https://docs.rs/tokio/latest/tokio/net/windows/named_pipe/index.html) · [Tonic UDS](https://docs.rs/tonic/latest/tonic/transport/server/struct.UdsConnectInfo.html) · [gRPC flow control](https://grpc.io/docs/guides/flow-control/)

**P6 buffer settings.** Pin `tokio-tungstenite` and its locked `tungstenite` to **0.30.0**, enabling only `handshake` locally. The first column below is verified in that tag. The two proposed profiles are starting values (inferred). [Pinned features](https://github.com/snapview/tokio-tungstenite/blob/v0.30.0/Cargo.toml) · [Pinned defaults](https://github.com/snapview/tungstenite-rs/blob/v0.30.0/src/protocol/mod.rs)

| Setting | Upstream default | Few local clients | Many mostly idle clients |
|---|---:|---:|---:|
| `read_buffer_size` | 128 KiB | 16 KiB | 4 KiB |
| `write_buffer_size` | 128 KiB | 0, eager writes | 16 KiB |
| `max_write_buffer_size` | `usize::MAX` | 2 MiB + 64 KiB | 2 MiB + 64 KiB |
| `max_message_size` | 64 MiB | 2 MiB | 2 MiB |
| `max_frame_size` | 16 MiB | 2 MiB | 2 MiB |

The read buffer reserves capacity eagerly. The write target is a batching threshold and its buffer starts empty. At 256 connections, the initial read-capacity arithmetic is **32 MiB** at the default versus **1 MiB** at 4 KiB. Actual RSS requires measurement. More importantly, tungstenite can reserve an entire permitted frame after reading its header. A semaphore acquired after `next()` returns is too late to cover that allocation. Size connection admission for simultaneous frame reads and fragmented messages, bound application queues separately, and enforce read deadlines. Apply the 2 MiB limit on outbound serialization too. [Frame allocation and writes](https://github.com/snapview/tungstenite-rs/blob/v0.30.0/src/protocol/frame/mod.rs) · [Fragment assembly](https://github.com/snapview/tungstenite-rs/blob/v0.30.0/src/protocol/message.rs)

**Local authentication.** A kernel peer-UID check is sufficient for Phase 2’s explicit same-user trust model (inferred). Use a private `0700` runtime directory, an owner-only socket, and refuse missing or mismatched credentials before Upgrade. Continue to bind every write to the session’s device grant. A token readable by the same UID adds little here. Docker deliberately grants authority to its socket group, Jupyter authenticates browser HTTP clients with a token, and Tailscale evaluates local socket identity and permissions. Keep TCP outside the local trust path. Remote use follows ADR 0024’s HTTPS/WSS rule, loopback exception, short-lived sessions and device challenge. [Docker socket authority](https://docs.docker.com/engine/install/linux-postinstall/) · [Jupyter authentication](https://jupyter-server.readthedocs.io/en/latest/operators/security.html) · [Tailscale LocalAPI permissions](https://github.com/tailscale/tailscale/blob/main/ipn/ipnserver/server.go) · [ADR 0024]( ~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md)

**Q7/P6 plan edit (inferred).** Add the profile, credit and admission rules to S2. In P6, run maximum-frame, fragmented-overflow, interrupted-multipart, slow-subscriber, wrong-UID and version-refusal cases on macOS and Linux. Measure interactive p99 during bulk transfer, idle RSS per connection and aggregate peak with simultaneous large reads. This review was read-only. Claude’s candidate measurements and end-to-end acceptance remain **unverified** here. [P6 baseline](~/gitclone/Deve-Notebook/docs/work/2.md:317)

| Decision | Recommended design | Alternatives rejected for Phase 2 and why | Evidence that would change the choice |
|---|---|---|---|
| Root container | Upstream age, write/read cap 17, explicit recovery at 18 | A private codec transfers parser and writer correctness to Deve. | Material release-build cost plus a reviewed, fuzzed alternative passing independent recovery tests. Joint cgroup peak decides the KDF cap. |
| Root custody and backup | Owner file, encrypted offline copy, optional verified 24-word card and public nonce | Keychain-first depends on a login environment. SLIP-39 adds quorum management. | Restore-drill failures, a demonstrated desktop presence workflow, or an owner requirement for split custody. |
| Device identity | PKCS#8 `0600` behind a signing interface | Mandatory hardware or interactive agents constrain Docker startup and supported message sizes. | A backend survives unattended restart and signs maximum-size B5 vectors with acceptable latency. |
| Wire encoding | Single JSON-RPC-shaped text object per message | CBOR and MessagePack add a decoder. Split binary attachments add cross-message state. | Representative bulk traffic makes JSON miss the memory, latency or throughput budget while a single CBOR envelope passes. |
| Transport and trust | WebSocket over private UDS, UID admission, bounded queues and resumable subscriptions | Length-prefixing duplicates framing. HTTP/2 adds a local stack. A same-user token duplicates existing access. | Measured subscription stalls or aggregate RSS beyond budget despite bounded delivery, or a requirement to isolate processes sharing one UID. |

## 3. Round 2: Codex's answers to R1–R4 (verbatim)

The question brief was R1, keeping `age` out of the server build; R2, the paper backup; R3, the JSON-RPC profile and MCP; R4, whether the measurements change Q7.

##### R1 — REFINE

**默认 CLI 和桌面启用 `owner`，服务端和 Docker 单独以 `--no-default-features` 构建。** Claude 的实验中，`age` 增加了 114 个 crate 和 587,328 字节。Phase 2 的 `init`、`grant`、`revoke` 和根密钥恢复都可在所有者 CLI 完成。host 仍须用根公钥验签、用设备钥签普通写入。Phase 5 从快照恢复账本和回执也须能在没有根私钥时完成。P4 的解密一致性检查应放在所有者创建或恢复密钥时，host 重启只核验公开材料。[体积实测](2026-12-02-phase2-q5-q7-study.md (section 1):11) · [P4 身份契约](~/gitclone/Deve-Notebook/docs/work/2.md:263) · [Phase 5 恢复门](~/gitclone/Deve-Notebook/docs/roadmap.md:100)

Phase 5 选 **(a)，以 (b) 实现导入**。服务器本地生成设备钥，所有者带外核对指纹，签发给该公钥的 `Grant`。服务器凭可信渠道取得的 `RepoId` 验证描述符，再验证授权及其依赖。包内已有 v1 根签名，外层无需另创签名格式。Phase 5b 的 epoch 清单同样由所有者签发。[B5 首次信任](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:300) · [ADR 0024 决策 4](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:115) · [Phase 5b](~/gitclone/Deve-Notebook/docs/roadmap.md:106)

专用镜像消除了镜像内解锁的开销，根文件仍应放在服务器卷外。Phase 2 承诺无界面单机使用，默认 CLI 与 host 仍可能同处 768 MB 限额。保留写入 `logN=17`、默认最多读 17、显式允许 18，也保留这种部署的联合峰值测量。[单机目标](~/gitclone/Deve-Notebook/docs/roadmap.md:46) · [P4 测量项](~/gitclone/Deve-Notebook/docs/work/2.md:284)

##### R2 — AGREE

**Phase 2 交付纸卡，`init` 提供可跳过的恢复演练。** 选 rust-bitcoin 的 `bip39` 3.0.0，仅由 `owner` 引入。许可证是 `CC0-1.0`。关闭默认 features 后，英文词表内置，唯一必选直接依赖是 `bitcoin_hashes`，无需启用随机数、Serde 或 Unicode 规范化。最终二进制增量尚未实测。[版本清单](https://raw.githubusercontent.com/rust-bitcoin/rust-bip39/v3.0.0/Cargo.toml)

卡上记录格式版本、24 个英文词、16 字节 nonce 的 32 个十六进制字符，以及可信 `RepoId`。选择验卡时，从纸面重输整卡，校验助记词并取回 **32 字节原始熵**，跳过钱包的 PBKDF2 派生。用恢复出的 Ed25519 公钥和 nonce 重算 `RepoId`，匹配才标记已验证。[BIP-39](https://bips.dev/39/) · [描述符与固定身份](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:302)

**完整纸卡和 `.age` 文件加口令能恢复同一根身份。** 账本、设备私钥和 Phase 5 的远程签发记录各有独立状态。签发记录的完整性无法确认时，暂停新的远程批准。[主数据清单](~/gitclone/Deve-Notebook/docs/work/2.md:32) · [签发记录恢复规则](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:132)

| 情形 | 恢复动作 |
|---|---|
| 机器丢失 | 在新机解开机外保存的 `.age`，或录入纸卡后设新口令。核对 `RepoId`，从独立备份恢复账本。设备钥也丢失时，授权新设备钥并吊销旧设备的全部授权。 |
| 忘记口令 | 用纸卡恢复原种子及 nonce，以新口令写出 `.age`。若只剩旧密文，根签名能力无法恢复。 |
| 纸卡丢失 | 用文件和口令重制同一卡。若原卡可能落入他人手中，按已复制处理。 |
| 纸卡被复制 | 副本已经持有根权限，修改文件口令无法收回。v1 无根轮换。用新根建立新仓库，迁入可信内容，重新授权设备并分发新 `RepoId`。旧签名历史仍归旧仓库。[v1 根密钥限制](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:145) |

##### R3 — REFINE

**Deve 独立命名，Phase 4 共享类型化命令目录。** MCP 实际调用的方法是 `tools/call`。适配器可以把 `params.name="doc_edit"` 映射到 `doc.edit`，点号本身也是 MCP 允许的字符。只暴露获准的业务工具，保留其参数、持久写 ID、回执和业务错误码。握手、分片和订阅额度属于会话协议。[MCP 工具规范](https://modelcontextprotocol.io/specification/2026-07-28/server/tools#calling-tools) · [Q1 命令目录](~/gitclone/Deve-Notebook/docs/work/2.md:90)

**`deve.v1` 明文禁止顶层数组，包括 `[]`。** 服务端整包返回一个 `-32600`、`id=null`，执行零个元素。独立请求可用不同调用 ID 并发，原子多 Op 写入仍是一个持久请求。JSON-RPC 2.0 定义了 batch，MCP 在 2025-06-18 移除了它。[JSON-RPC §6](https://www.jsonrpc.org/specification#batch) · [MCP 修订记录](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2025-06-18/changelog.mdx)

##### R4 — REFINE

**保留本地 WebSocket、远端 WSS 和 Phase 2 的 JSON/base64。** Claude 实测的是 **0.28.0**。500 条空闲连接在读缓冲 4 KiB、写阈值 0 时平均增加 6,980 B RSS，默认配置为 134,480 B。延迟测试用了默认缓冲，200 B 和 1.398 MB 文本回显的 p50 分别为 6.6 µs、4.69 ms，大包长度前缀对照为 1.66 ms。另测的 0.94 ms 是 JSON/base64 编解码，0.03 ms 对照用的是 JSON 头加原始字节。普通编辑发送命令，大帧差距应由混合负载下的小命令 p99 和峰值 RSS 决定是否引入二进制编码。0.30.0 的两档配置尚待实测。[实验数据](2026-12-02-phase2-q5-q7-study.md (section 1):29) · [版本锁](2026-12-02-q5-q7-exp/Cargo.lock:1555) · [测试驱动](2026-12-02-q5-q7-exp/run_ipc.py:38)

macOS 的 `sun_path[104]` 要给结尾 NUL 留一字节，完整路径最多 **103 字节**。P6 应在 `0700` 的短运行目录里按数据库实例生成短名，让同一 `RepoId` 的两份恢复副本各有端点。[Apple `sockaddr_un`](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/sys/un.h) · [Q6 端点约束](~/gitclone/Deve-Notebook/docs/work/2.md:102)

| Item | Settled | Plan edit |
|---|---|---|
| R1 | 所有者构建持根，服务端验签 | Q5/P4 分别检查两种构建的依赖树，验证无根重启和同机解锁峰值 |
| R2 | Phase 2 提供可选验卡 | P4 加标准向量、两路恢复同一 `RepoId`、错误 nonce 拒绝 |
| R3 | 共享命令目录，禁止 batch | S2 加混合数组零副作用测试，Phase 4 验证 MCP 错误码一致性 |
| R4 | WebSocket/JSON，短私有端点 | P6 在 macOS/Linux 复测 0.30.0 的两档缓冲、读帧前准入及混载峰值，并覆盖 macOS 103/104 字节边界 |
