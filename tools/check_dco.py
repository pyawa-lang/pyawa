#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Check DCO sign-offs on commits introduced by a pull request."""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys

SIGNOFF = re.compile(r"^Signed-off-by:\s+.*<([^>]+)>\s*$", re.IGNORECASE | re.MULTILINE)


def git(*args: str) -> str:
    result = subprocess.run(["git", *args], check=False, capture_output=True, text=True)
    if result.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {result.stderr.strip()}")
    return result.stdout


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--base", default=os.environ.get("DCO_BASE_SHA", ""))
    args = parser.parse_args()

    base = args.base
    if not base:
        base_ref = os.environ.get("GITHUB_BASE_REF", "")
        if base_ref:
            base = git("merge-base", "HEAD", f"origin/{base_ref}").strip()
        else:
            base = git("rev-parse", "HEAD^").strip()
    else:
        try:
            git("cat-file", "-e", f"{base}^{{commit}}")
        except RuntimeError:
            git("fetch", "--no-tags", "origin", base)
        base = git("merge-base", base, "HEAD").strip()

    commits = [line for line in git("rev-list", "--no-merges", f"{base}..HEAD").splitlines() if line]
    failures = []
    for commit in commits:
        subject = git("show", "-s", "--format=%s", commit).strip()
        author_email = git("show", "-s", "--format=%ae", commit).strip().lower()
        body = git("show", "-s", "--format=%B", commit)
        signoffs = [email.strip().lower() for email in SIGNOFF.findall(body)]
        if author_email not in signoffs:
            failures.append(f"{commit[:12]} {subject}: missing Signed-off-by for {author_email}")

    if failures:
        print("DCO check failed:", file=sys.stderr)
        print("\n".join(failures), file=sys.stderr)
        print("Use `git commit -s` (or add `Signed-off-by: Name <email>`) and update the PR.", file=sys.stderr)
        return 1

    print(f"DCO check passed ({len(commits)} commit(s) after {base[:12]}).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
