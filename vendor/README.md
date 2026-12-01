# IMAP compatibility/security patch and license notices

`imap-2.4.1` is the crates.io source with a narrow dependency-feature change: nom 5.1.3 uses `default-features=false` and `features=["std"]`. IMAP parses integers and does not need nom's optional lexical floating-point implementation. Disabling it removes lexical-core 0.7.6 and RUSTSEC-2023-0086. Upstream imap-proto 0.10.2 already disables this feature; it is not patched. Parser/transport tests run with the patched imap package. Original license/source metadata is preserved.

`licenses/` contains upstream license texts missing from published crate archives. Each file records the crate version, source-archive URL and exact upstream revision/URL. Older archives without VCS metadata are explicitly labeled. Where upstream declares Apache-2.0 as a license choice but supplies no license text, Apache-2.0 is selected and its full text is included with the declared authors. MPL-covered dependencies include source-archive links; the corresponding unmodified covered source is available from those archives.

No advisory is suppressed. The legacy IMAP adapter and informational maintenance notices remain tracked in docs/SECURITY.md.
