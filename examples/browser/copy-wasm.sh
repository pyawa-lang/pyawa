#!/bin/sh
# SPDX-FileCopyrightText: 2026 baitang-bt
# SPDX-License-Identifier: MIT OR Apache-2.0
# 把 release 的 pyawa_runtime.wasm 和 pyawa-jit.js 原样拷到本目录。
# HTML/JS 不内嵌字节；手机用「文件」打开时只能看见这一夹。
set -eu
here=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
wasm="$root/target/wasm32-unknown-unknown/release/pyawa_runtime.wasm"
jit="$root/crates/pyawa-jit/js/pyawa-jit.js"
if [ ! -f "$wasm" ]; then
  echo "找不到 $wasm" >&2
  echo "先执行：tools/cargo.sh build --workspace --lib --target wasm32-unknown-unknown --release" >&2
  exit 1
fi
cp "$wasm" "$here/pyawa_runtime.wasm"
cp "$jit" "$here/pyawa-jit.js"
echo "已复制到 $here"
