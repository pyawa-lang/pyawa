// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
/// **帧池容量上限**：实例的帧对象池与每个 code object 的三类帧缓冲池**共用这一处**。
///
/// 旧值 64 只够浅调用：`sumr(900)` 这类线性递归在深度 64 之后，每一层都要新建 `Frame`
/// （连同 locals／stack 两个 `Vec`）—— 深层每调用 374 ns vs 浅层 186 ns 的差距就是这笔。
///
/// 取值＝**默认递归上限** [`crate::instance::MAX_CALL_DEPTH`]：一整条默认递归链的帧正好装得下。
/// 再深（`setrecursionlimit` 可升到 10000）就照旧逐层分配 —— 池只做复用，不改变语义。
///
/// 常驻量是程序**实际到达过**的最大深度（池只在帧归还时增长），不是这个上限。
pub(crate) const FRAME_POOL_CAP: usize = crate::instance::MAX_CALL_DEPTH;

