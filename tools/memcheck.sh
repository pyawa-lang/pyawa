#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 baitang-bt
# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# **内存安全检查仪器**（无需 root）
#
# 引擎按本机选择，判定口径相同：invalid read/write、double free、未初始化导致的信号死亡。
# - 有 `valgrind` 就用它（`--leak-check=no`；泄漏另由 `PYAWA_DANGLING=1` 负责）。
# - Linux 且没有 valgrind：`apt-get download` ＋ `dpkg-deb -x` 解到 `target/valgrind/`。
# - Darwin：没有 valgrind、也没有 apt。用系统 `libgmalloc`（Guard Malloc）包住被测进程；
#   堆越界／重复释放会在 stderr 留下 GuardMalloc 诊断或直接被信号打死（退出码 ≥128）。
#
# 用法：
#   tools/memcheck.sh --setup            # 自举当前平台的引擎
#   tools/memcheck.sh                    # 默认跑 40 个语料用例
#   tools/memcheck.sh --full             # 全量语料
#   tools/memcheck.sh --limit 100        # 指定前 N 个用例
#   tools/memcheck.sh --bin target/release/pyawa
#
# 慢约 20–50× ⇒ 默认只跑子集；`--full` 才全量。
# 结果：`target/memcheck.tsv`（逐用例）＋ 一行汇总；**有错 exit 99**。
# bash 3.2（macOS 自带）可用：不用 `mapfile`。
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VG_DIR="$ROOT/target/valgrind"
VG="${VG:-}"
OUT="$ROOT/target/memcheck.tsv"
OS="$(uname -s)"
ENGINE=""

# 选定本机引擎。成功时设置 ENGINE=valgrind|gmalloc，valgrind 时再设置 VG。
pick_engine() {
  if command -v valgrind >/dev/null 2>&1; then
    VG="$(command -v valgrind)"
    ENGINE=valgrind
    return 0
  fi
  if [ -x "$VG_DIR/extract/usr/bin/valgrind" ]; then
    VG="$VG_DIR/extract/usr/bin/valgrind"
    ENGINE=valgrind
    echo "  使用本地前缀 valgrind ✓ $VG" >&2
    return 0
  fi
  if [ "$OS" = "Linux" ] && command -v apt-get >/dev/null 2>&1 && command -v dpkg-deb >/dev/null 2>&1; then
    mkdir -p "$VG_DIR"
    ( cd "$VG_DIR" && apt-get download valgrind >/dev/null 2>&1 ) || {
      echo "  下载失败 ✗（无网／apt 源不可用）" >&2
      return 1
    }
    for d in "$VG_DIR"/*.deb; do
      dpkg-deb -x "$d" "$VG_DIR/extract"
    done
    VG="$VG_DIR/extract/usr/bin/valgrind"
    [ -x "$VG" ] || { echo "  解包后仍找不到 valgrind ✗" >&2; return 1; }
    ENGINE=valgrind
    return 0
  fi
  if [ "$OS" = "Darwin" ] && [ -f /usr/lib/libgmalloc.dylib ]; then
    ENGINE=gmalloc
    return 0
  fi
  echo "  没有可用的内存检查器 ✗（Linux 需要 valgrind 或 apt；Darwin 需要 /usr/lib/libgmalloc.dylib）" >&2
  return 1
}

LIMIT=40; BIN="$ROOT/target/debug/pyawa"; DO_SETUP=0
while [ $# -gt 0 ]; do
  case "$1" in
    --setup) DO_SETUP=1; shift ;;
    --full) LIMIT=0; shift ;;
    --limit) LIMIT="$2"; shift 2 ;;
    --bin) BIN="$2"; shift 2 ;;
    *) echo "未知参数：$1" >&2; exit 2 ;;
  esac
done

pick_engine || exit 2
if [ "$DO_SETUP" = "1" ]; then
  if [ "$ENGINE" = "valgrind" ]; then
    echo "  valgrind 就绪 ✓ $("$VG" --version 2>/dev/null | head -1)"
  else
    echo "  Darwin Guard Malloc 就绪 ✓ /usr/lib/libgmalloc.dylib"
  fi
  exit 0
fi
[ -x "$BIN" ] || { echo "找不到 CLI：$BIN" >&2; exit 2; }

if [ "$ENGINE" = "valgrind" ]; then
  # 只有 apt 解出来的那份才要改库路径；系统 valgrind 用自己的 VALGRIND_LIB。
  if [ "$VG" = "$VG_DIR/extract/usr/bin/valgrind" ]; then
    export VALGRIND_LIB="$VG_DIR/extract/usr/libexec/valgrind"
  fi
  export MALLOC_CHECK_=3 MALLOC_PERTURB_=165
  echo "memcheck 引擎：valgrind（$("$VG" --version 2>/dev/null | head -1)）"
else
  echo "memcheck 引擎：Darwin Guard Malloc（libgmalloc；无 valgrind／无 apt）"
fi

CASES=()
while IFS= read -r line; do
  [ -n "$line" ] && CASES+=("$line")
done < <(find "$ROOT/tests/conformance" -name '*.py' 2>/dev/null | sort)
[ "${#CASES[@]}" -eq 0 ] && { echo "找不到语料 .py ✗" >&2; exit 2; }
if [ "$LIMIT" -gt 0 ] && [ "${#CASES[@]}" -gt "$LIMIT" ]; then
  CASES=("${CASES[@]:0:$LIMIT}")
fi

# 跑一个用例。打印两列：错误条数、备注。退出码不往外传（调用方看这两列）。
run_one() {
  local c="$1" log rc n note
  log=$(mktemp)
  note=""
  n=0
  if [ "$ENGINE" = "valgrind" ]; then
    "$VG" --error-exitcode=99 --leak-check=no --track-origins=yes \
          --errors-for-leak-kinds=none -q "$BIN" "$c" >/dev/null 2>"$log"
    rc=$?
    n=$(grep -oE 'ERROR SUMMARY: [0-9]+' "$log" | grep -oE '[0-9]+' | head -1)
    [ -z "${n:-}" ] && n=0
    if [ "$n" -gt 0 ] 2>/dev/null; then
      note="$(grep -m1 -E 'Invalid |double free|uninitialised' "$log" | cut -c1-110)"
    fi
  else
    # 只包被测进程，不把 Guard Malloc 插进本 shell。
    env DYLD_INSERT_LIBRARIES=/usr/lib/libgmalloc.dylib MALLOC_FILL_SPACE=1 \
      "$BIN" "$c" >/dev/null 2>"$log"
    rc=$?
    n=$(grep -E 'Attempting to |malloc: \*\*\*|double free|unallocated memory|invalid address' "$log" | wc -l | tr -d ' ')
    [ -z "${n:-}" ] && n=0
    if [ "$n" -gt 0 ] 2>/dev/null; then
      note="$(grep -m1 -E 'Attempting to |malloc: \*\*\*|double free|unallocated memory|invalid address' "$log" | cut -c1-110)"
    fi
  fi
  # 非零退出分两类：rc≥128 是信号（SIGSEGV／SIGABRT ⇒ 真问题）；
  # 退出 1 在语料里常常是故意的 NameError，只记数。
  if [ "$rc" -ne 0 ]; then
    if [ "$rc" -ge 128 ]; then
      [ -n "$note" ] || note="signal=$rc"
    else
      [ -n "$note" ] || note="exit=$rc"
    fi
  fi
  printf '%s\t%s\t%s\n' "$n" "$rc" "$note"
  rm -f "$log"
}

errs=0; bad=0; nonzero=0
: > "$OUT"
printf "file\terrors\tnote\n" >> "$OUT"
for c in "${CASES[@]}"; do
  IFS=$'\t' read -r n rc note <<EOF
$(run_one "$c")
EOF
  if [ "$rc" -ne 0 ]; then
    if [ "$rc" -ge 128 ]; then
      bad=$((bad + 1))
    else
      nonzero=$((nonzero + 1))
    fi
  fi
  if [ "$n" -gt 0 ] 2>/dev/null; then
    errs=$((errs + n))
    bad=$((bad + 1))
  fi
  printf "%s\t%s\t%s\n" "$(basename "$c")" "$n" "$note" >> "$OUT"
done

echo "memcheck：${#CASES[@]} 个用例 ｜ 累计错误 $errs ｜ 内存问题用例 $bad ｜ 非零退出（非信号）$nonzero"
echo "  明细 → $OUT"
if [ "$errs" -gt 0 ] || [ "$bad" -gt 0 ]; then exit 99; fi
if [ "$ENGINE" = "valgrind" ]; then
  echo "  ✓ 无 invalid read/write／double free／uninitialised"
else
  echo "  ✓ Guard Malloc 无堆越界／重复释放／信号死亡"
fi
