<!--
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->

# Third-party licenses

## CPython 3.14 standard library

`Lib/` is the CPython 3.14 pure-Python standard library, synchronized verbatim.
It is distributed under the Python Software Foundation License 2.0
(`PSF-2.0`). Existing per-file SPDX headers inside `Lib/` are retained and
override the repository-level `Lib/**` annotation. See
[`LICENSES/PSF-2.0.txt`](LICENSES/PSF-2.0.txt).

Some generated tables and test fixtures are produced by probing CPython 3.14;
they carry no copyright holder and are annotated `PSF-2.0` in `REUSE.toml`.

## Cranelift / wasmtime components

`pyawa-jit` depends on Cranelift (locked in `Cargo.lock`), distributed under
`Apache-2.0 WITH LLVM-exception`. See
[`LICENSES/Apache-2.0.txt`](LICENSES/Apache-2.0.txt).

```text
---- LLVM Exceptions to the Apache 2.0 License ----

   As an exception, if, as a result of your compiling your source code, portions
   of this Software are embedded into an Object form of such source code, you
   may redistribute such embedded portions in such Object form without complying
   with the conditions of Sections 4(a), 4(b) and 4(d) of the License.

   In addition, if you combine or link compiled forms of this Software with
   software that is licensed under the GPLv2 ("Combined Software") and if a
   court of competent jurisdiction determines that the patent provision (Section
   3), the indemnity provision (Section 9) or other Section of the License
   conflicts with the conditions of the GPLv2, you may retroactively and
   prospectively choose to deem waived or otherwise exclude such Section(s) of
   the License, but only in their entirety and only with respect to the Combined
   Software.
```

## Cargo dependencies

Other third-party Rust crates are locked in `Cargo.lock` and retain their own
licenses. This repository's project license does not replace those licenses.

## Developer Certificate of Origin text

`DCO.md` reproduces the Developer Certificate of Origin 1.1. Its text is
copyright (C) 2004, 2006 The Linux Foundation and its contributors and is
distributed under `LicenseRef-DCO-1.1`, which permits verbatim copying and does
not permit modification. See [`DCO.md`](DCO.md) and
[`LICENSES/LicenseRef-DCO-1.1.txt`](LICENSES/LicenseRef-DCO-1.1.txt).

The DCO is a contribution certification, not a license for project code, and it
does not alter the project's `MIT OR Apache-2.0` license.
