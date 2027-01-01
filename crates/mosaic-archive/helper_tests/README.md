# Archive engine: real capabilities and reproducible checks

> Current overlay on this baseline: [capabilities, restrictions and exact checks (RU)](../../../docs/archive/20261230-conformance.ru.md). The optional licensed RAR backend is not part of the default runtime.

The original ZIP implementation in Mosaic Files uses Rust's zip crate for member metadata, cancellation, regular-file staging and no-clobber creation. It is not a TAR/RAR backend. The standalone GTK application invokes a separate, bounded process; it never implements an archive codec. The old ZIP component is retained for interoperability tests; production Mosaic Files now delegates to the standalone application. The native worker disallows extraction-to-disk library calls: a checked reader emits numbered members and bounded chunks, and the host's security module decides what may be published.

| Operation | Backend and boundary |
|---|---|
| ZIP create/read | libarchive Store/Deflate. With official 7-Zip, additional Zip methods BZip2, LZMA, PPMd and Deflate64. The latter is read via 7-Zip; unsupported method/record variants fail. |
| ZIP password | AES-256 via the selected library. Directory names are not encrypted in ZIP. The job and, where needed, two fixed-input prompt lines travel over private stdin, not through arguments, storage, environment or logs. |
| Plain ZIP update | The Python standard library streams into a separate file for edit/add/remove/rename/new folder and explicit synchronization. Preview shows added/replaced/removed names, and the worker recomputes the plan before publication. Basic modes, comments and DOS modification dates are carried where possible; source flags, extra fields/ACLs and byte-identical compressed representations are **not** promised. Password-protected and unsupported-method inputs are read-only. |
| 7z create/read | libarchive for regular archives. Official 7-Zip for encrypted headers, solid settings, thread tuning and read-only additional formats. Supported native methods: LZMA2, LZMA, Deflate, BZip2, PPMd and Copy. Subject to codec memory limits; the official writer stages validated files in private bounded temporary storage. When a safe, unambiguous entry listing cannot be obtained, the worker refuses the operation. |
| Volumes | Regular 7z byte volumes, 1–999; selecting a later numbered part resolves the set. Native multi-file reads and the official reader do not concatenate a second full archive on disk. Missing intermediate parts fail before decoding; missing tails are verified by the decoder. Writing stages bytes, verifies no matching volume exists, publishes without replacing any file, and exposes .001 last. Several files are not a single filesystem-atomic transaction. |
| TAR | PAX, TAR.GZ, TAR.BZ2, TAR.XZ, TAR.ZST and TAR.LZ4. No TAR password or in-place edits. A standalone recognized compressed stream can be read without inventing timestamps, sizes or owner fields. An ordinary unrecognized file is **not** treated as raw archive data. |
| RAR / RAR5 | Read-only via libarchive. Standard numbered partN.rar and classic .rar/.rNN layouts use ordered input files. Solid handling and encryption depend on the linked decoder. An unsupported protected variant is reported, not silently recovered. No RAR writer, proprietary external RAR tool or bespoke repair. |
| Other read-only containers | CPIO, AR/DEB, CAB, LHA, ISO, XAR and recognized compressed package payloads via the specific libarchive decoders. WIM and ARJ via the packaged 7-Zip. ZIP-based JAR/APK are archives, not packages to run or install. The engine does not execute self-extracting binaries. |
| Limits | Non-secret filenames are displayed only when provided by the format. A normal list has up to 200,000 headers and an 80 MiB metadata budget; selection data is streamed in 64 KiB chunks. Expansion, file descriptors, CPU, filesystem and time have separate limits. This release does not claim million-file indexing, arbitrary header recovery or universal encoding support. |

## Dependencies and provenance

- [libarchive](https://www.libarchive.org/), pinned by the Nix worker: BSD-family licensing, with component-specific notices in [COPYING](https://github.com/libarchive/libarchive/blob/master/COPYING). Uses packaged compression/cryptographic providers; no algorithm is reimplemented.
- [Official 7-Zip](https://www.7-zip.org/license.txt): LGPL and BSD portions; upstream also documents unRAR-specific restrictions. The Nix build here does not enable its non-free unRAR component; no RAR compressor is shipped.
- [Python](https://docs.python.org/3/library/zipfile.html), PSF license: ZIP rewrite and supplemental central-directory metadata. Missing optional properties stay absent. The native libarchive adapter is isolated using Python's standard ctypes.
- [Kernel and bwrap isolation](https://github.com/containers/bubblewrap): the launcher pins explicitly supplied inputs, only a controlled runtime closure is visible, and the host validates output before committing it.

## Reproduce

Pass the packaged `mosaic-archive-worker` executable, **not** python or a terminal, to:

```sh
python3 crates/mosaic-archive/helper_tests/packaged.py /path/to/bin/mosaic-archive-worker \
    --upstream /path/to/libarchive-3.8.11.tar.xz
```

All test inputs are generated, except four positive RAR cases from the authenticated upstream release tarball. The script reads only those named test resources; it does not install or execute their contents. It checks the uncompressed payloads against reference SHA-256 values, including four-part RAR and eight-part RAR5. The checks also open an archive without an extension, test Unicode member names, verify eight create formats, verify known-password data and encrypted filenames, and round-trip four additional ZIP methods both with and without a password.

The Rust tests exercise the production host-to-sandbox transport and actual file publication, including add/rename/replace/new folder/remove, previously existing target, split archive opened from a middle part, missing part, and a synchronization plan that no longer matches. These tests are explicitly ignored in default builds because nested user namespaces may be unavailable in the Nix build sandbox. To require a real pass, compile with the packaged worker and run `cargo test -p mosaic-archive --lib backend::tests -- --ignored` outside that nested sandbox. The tests fail if the worker is absent; an unconfigured developer build is not evidence for the packaged operations.

The script prints wall time for the complete invocation, including launching the isolated worker; it is **not** a codec throughput ranking. On the scoped Linux check with 151,552 bytes of repetitive Unicode text and one warmed run per format, end-to-end create was 0.086–0.138 seconds and stream was 0.087–0.139 seconds. Such tiny inputs measure mostly startup. Use the separate corpus benchmark for representative comparisons. Broad hardware, huge-file and million-file stress tests were not performed here.

## Classic archive manager additions

- ZIP global comments: UTF-8 ≤65,535 bytes, ZIP only; the worker reads the bounded terminal EOCD comment as raw bytes. Non-UTF-8 displays a lossy preview. For plain editable ZIP comment-only changes preserve compressed member bytes by copying the file and adjusting the terminal comment before host publication. Ambiguous end records are refused.
- Dictionary choices: 1/4/8/16/32 MiB for official 7-Zip LZMA or LZMA2, subject to resource limits; no SFX module is packaged.
- Extraction Update and Fresh compare recorded timestamps before applying an independent conflict policy; Fresh never creates a new file/directory. Optional keep-broken recovery is restricted to the exact plain ZIP CRC mismatch and nonzero data already safely staged. It publishes only a separate marked, non-executable partial copy, never reports successful extraction or overwrites existing output. Other errors discard staging.
- Extraction pause is acknowledged only on the host stream boundary; the bounded decoder pipe may contain pending data and the operation timeout remains active. Other engine phases cannot be safely paused. Private paths are kept out of public job summaries.
- `classic.py` is a synthetic direct worker regression, while `packaged.py` uses the real no-network guarded worker for ZIP comments and dictionary roundtrips. The ignored Rust CRC recovery test requires the candidate packaged worker.
