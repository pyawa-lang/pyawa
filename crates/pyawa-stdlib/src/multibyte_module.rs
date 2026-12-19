// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`_multibytecodec`**：CJK 多字节编解码族的**共享引擎**（`_codecs_jp` 一族 ＋ `encodings/*` 的底座）。
//!
//! ## 为什么有这个模块
//!
//! CPython 的 `_codecs_jp`／`_codecs_cn`／`_codecs_kr`／`_codecs_tw` 是 **C 模块**
//! （`Modules/cjkcodecs/`），映射表在 C 里；`Lib/` 里拿不到。`Lib/encodings/cp932.py` 等
//! 逐字同步后，`import encodings.cp932` 会卡在 `No module named '_codecs_jp'`
//! ⇒ 表的**数据**从参照 `python3` dump、本模块实现**状态机**（同 `_sre` 的形态：数据与引擎分开）。
//!
//! ## 数据生成路径（**一处真相**）
//!
//! ```text
//! python3 tools/gen_codec_tables.py --family jp --emit
//!   ⇒ crates/pyawa-stdlib/src/codec_tables/jp.txt   （生成物，禁止手改）
//! ```
//!
//! 该文件由本模块 `include_str!` 读入，**首次用到时**解析成按码位／字节序列排序的数组。
//! 文本格式见生成脚本的模块 doc（`E`＝编码方向，`D`＝解码方向；两个方向**都 dump**，
//! 本模块不做反向推导 —— 反向会丢掉 cp932／big5 的重复映射与 JIS X 0213 的组合字符）。
//!
//! ## 本层真实现（照参照逐条对拍）
//!
//! - `MultibyteCodec.encode(input, errors='strict')` ⇒ `(bytes, 消耗码位数)`；
//!   `MultibyteCodec.decode(input, errors='strict')` ⇒ `(str, 消耗字节数)`
//!   （**返回形态照参照**：是二元组，不是裸 bytes／str ✓）。
//! - `errors=strict`：错误文案照参照（`'cp932' codec can't encode character '\u2603' in
//!   position 1: illegal multibyte sequence`；解码的 `incomplete`／`illegal` 分型与
//!   `bytes in position 0-1` 复数形态 ✓）。
//! - `errors=ignore`：按**错误单元**跳过（非法字节 1 个；输入末尾截断的多字节前缀整段跳）；
//!   `errors=replace`：非法字节每个替换成 `\uFFFD`，末尾截断前缀整段替换成一个 `\uFFFD`
//!   （均照参照实测口径 ✓）。
//! - `MultibyteIncrementalEncoder`／`MultibyteIncrementalDecoder`：真实现（缓冲尾部截断字节、
//!   `final` 语义、`reset`／`getstate`／`setstate`）。
//! - `MultibyteStreamReader`／`MultibyteStreamWriter`：**空基类** ✓ —— `Lib/encodings/*.py` 的
//!   `class StreamReader(Codec, mbc.MultibyteStreamReader, codecs.StreamReader)` 里，
//!   `read`／`write` 由 `codecs.StreamReader`／`StreamWriter`（纯 Python）按 `self.decode`／
//!   `self.encode` 的元组契约实现 ⇒ 这里不需要重复实现 ✓（照参照的 MRO 逐字）。
//!
//! ## 已落族（4 族／14 个 `Lib/encodings/*` 模块）
//!
//! - **`_codecs_jp`**（round 10，7 个）：`cp932`／`euc_jp`／`euc_jis_2004`／`euc_jisx0213`／
//!   `shift_jis`／`shift_jis_2004`／`shift_jisx0213`；
//! - **`_codecs_cn`**（round 11，2 个）：`gb2312`／`gbk`（`cp936` 是 `gbk` 的别名，不另设模块 ✓）；
//! - **`_codecs_tw`**（round 12，2 个）：`big5`／`cp950`；
//! - **`_codecs_kr`**（round 12，3 个）：`euc_kr`／`cp949`／`johab`。
//!
//! 数据文件：`codec_tables/{jp,cn,tw,kr}.txt`，同一条生成命令 `--family {jp,cn,tw,kr} --emit`。
//! **吸收态长前缀**（`L` 行）：`euc_kr` 的谚文分解是 **8 字节**定长序列，解码器对
//! `a4d4` 之后**任何**字节都还报 `incomplete` ⇒ BFS 展开会指数爆炸，生成器把它记成
//! 「长前缀 → 总长」，本引擎一步跳到总长再查表（错误分型/`replace` 跨度与逐层展开等价 ✓）。
//!
//! ## 如实缺口（`CM-6`，不伪造）
//!
//! - `_codecs_hk` 的表**尚未生成** ⇒ `import encodings.big5hkscs` 仍报 `No module named '_codecs_hk'`；
//!   `gb18030`（4 字节区间 ≈ 110 万码位）与 `hz`（有状态 7-bit）需要各自的表示，生成器明确拒绝
//!   （理由在 `tools/gen_codec_tables.py`）；`_codecs_iso2022`（`euc_jp` 的 ISO-2022 族）未做 ⇒
//!   `import encodings.iso2022_*` 仍失败。
//! - **自定义错误处理器**（`codecs.register_error` 注册的名字）调用时如实报
//!   `NotImplementedError`（本层的异常对象不带 `object`／`start`／`end` 结构化字段）；
//!   未注册的名字照参照报 `LookupError: unknown error handler name '...'` ✓。
//! - 编码入口对**任意对象**先 `str(obj)` 再编码（照参照 ✓）；解码入口要求 bytes-like
//!   （照参照报 `TypeError: a bytes-like object is required, not '...'` ✓）。

use core::ptr::NonNull;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use pyawa_core::{ExecError, Header, Instance, NativeFn};

mod tables;
pub(crate) use tables::*;
pub use tables::{NAME};
mod module;
pub(crate) use module::*;
pub use module::{build, supported_codecs};
