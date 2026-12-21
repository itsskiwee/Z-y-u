# Embedded TLS

This directory contains embedded-tls 0.19.0 from
https://github.com/drogue-iot/embedded-tls under Apache-2.0.
The upstream license is included in `LICENSE`.

Zìyóu enables the `alloc` feature and patches the blocking client to
reassemble bounded TLS 1.3 handshake messages across records. The client
requires a verifier, a certificate, and a valid CertificateVerify before
accepting Finished. The allocation-enabled path currently requires
certificate authentication and does not support PSK-only handshakes.

The browser's certificate verifier lives in `crates/browser/src/crypto.rs`.
Its host tests include a captured Instagram certificate chain and an optional
live handshake. The QEMU tests cover rejection of an untrusted certificate.
