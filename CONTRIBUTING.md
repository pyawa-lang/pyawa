<!--
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->

# Contributing

## Developer Certificate of Origin (DCO)

Every commit submitted to this project must include a
`Signed-off-by` trailer certifying the
[Developer Certificate of Origin](DCO.md) (DCO 1.1). The DCO text itself is
provided under [`LicenseRef-DCO-1.1`](LICENSES/LicenseRef-DCO-1.1.txt).

Use Git's sign-off option when creating commits:

```sh
git commit -s
```

or add the trailer manually:

```text
Signed-off-by: Your Name <you@example.com>
```

The sign-off email must match the commit author's email. The DCO records the
contributor's certification; it is not a copyright assignment and does not
change the project's `MIT OR Apache-2.0` license.

Pull requests are checked by the `DCO 签名检查` workflow. Existing `main`
history is not rewritten or retroactively checked; the check applies to
commits introduced by a pull request.
