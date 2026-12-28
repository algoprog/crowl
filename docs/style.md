# How the code is written

- Plain words in names, comments and messages. A comment says why, or what is not obvious; it never repeats the code.
- Every message a user can see says what happened and what to do, without codes or jargon.
- Settings live in `crates/crowler-core/src/config.rs`; nothing a user may want to change is a constant elsewhere.
- Reading never changes what is read: databases of other apps are opened read-only (copied first when they are in use).
- Nothing about the user, their files or their accounts goes to a log, an error text or a server that they did not set.
- No `unwrap` or `expect` outside tests. A thing that cannot be read is skipped, counted and named.
- Tests use made-up data, never the data of the person who runs them.
- Rust 2024, stable. macOS, Windows and Linux: what only one of them can do is behind `cfg`, with a sensible fallback.
- Libraries must fit AGPL-3.0 (MIT, Apache-2.0, BSD, MPL-2.0, ISC, Zlib, Boost, Unicode).
