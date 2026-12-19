// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub const NAME: &str = "_sre";

/// 模块的 `__doc__`（与参照实现同源的一句话）。
pub const DOC: &str = "SRE regex support (Pyawa's built-in; the engine itself is a Rust crate).";

/// `re/_constants.py:16` 的 `MAGIC`（`re/_compiler.py:18` 会断言两者相等 ✓）。
pub const MAGIC: i64 = 20230612;

/// 码元宽度（`re/_compiler.py:397` 的 `_CODEBITS = _sre.CODESIZE * 8` ✓）。
pub const CODESIZE: i64 = 4;

/// 重复次数上限（`re/_constants.py:18` 直接 `from _sre import MAXREPEAT` ✓）。
pub const MAXREPEAT: i64 = 4294967295;

/// 分组数上限（同上 ✓）。
pub const MAXGROUPS: i64 = 1073741823;


pub(crate) fn make_native(instance: &Instance, name: &str, handler: pyawa_core::NativeFn) -> NonNull<Header> {
    let ty = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记");
    let object = instance.alloc(pyawa_core::BuiltinFunctionObject::new(
        ty,
        Box::leak(name.to_owned().into_boxed_str()),
        core::cell::Cell::new(handler),
    ));
    object.into_raw().cast::<Header>()
}

/// `_sre.unicode_iscased(cp)` ✓：**收整数码点**（不是字符串 ✗ —— 我先前误传 `str` ⇒ `TypeError` ✓）。
pub(crate) fn unicode_iscased_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let code = args.first().and_then(|value| instance.int_value(*value)).unwrap_or(-1);
    // **"cased" 要连 titlecase 一起算** ✓（实测：`unicode_iscased(453)`（`ǅ` U+01C5，Lt 类）
    // 参照给 `True` ✗ 而我先前只判 `is_lowercase()||is_uppercase()` ⇒ 给 `False` ✗）。
    // 判据改成"**大小写映射会改变它**" ✓ —— 对 Lt 也成立 ✓，且与参照的 `cased` 口径一致 ✓。
    let cased = char::from_u32(code as u32)
        .map(|character| {
            character.to_lowercase().next() != Some(character)
                || character.to_uppercase().next() != Some(character)
        })
        .unwrap_or(false);
    Ok(instance.retain(instance.singletons().boolean(cased)))
}

/// `_sre.ascii_iscased(cp)` ✓：只认 ASCII 字母 ✓。
pub(crate) fn ascii_iscased_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let code = args.first().and_then(|value| instance.int_value(*value)).unwrap_or(-1);
    let cased = u32::try_from(code)
        .ok()
        .and_then(char::from_u32)
        .map(|character| character.is_ascii_alphabetic())
        .unwrap_or(false);
    Ok(instance.retain(instance.singletons().boolean(cased)))
}

/// `_sre.unicode_tolower(cp)` ✓（返回**整数码点** ✓）。
pub(crate) fn unicode_tolower_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let code = args.first().and_then(|value| instance.int_value(*value)).unwrap_or(-1);
    let lowered = u32::try_from(code)
        .ok()
        .and_then(char::from_u32)
        .and_then(|character| character.to_lowercase().next())
        .map(|character| character as i64)
        .unwrap_or(code);
    Ok(instance.new_int(lowered))
}

/// `_sre.ascii_tolower(cp)` ✓。
pub(crate) fn ascii_tolower_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let code = args.first().and_then(|value| instance.int_value(*value)).unwrap_or(-1);
    let lowered = u32::try_from(code)
        .map(|value| {
            if value < 128 {
                ((value as u8).to_ascii_lowercase()) as i64
            } else {
                code
            }
        })
        .unwrap_or(code);
    Ok(instance.new_int(lowered))
}


// **每实例状态（`CX-3`／`T-CX-3`：禁止进程级对象表）** —— 见本文件"状态归属"一节（`ensure_class` 之前）。
use std::sync::Mutex;

// ==== 两档引擎（task-17 ✓）=========================================================================
//
// **为什么两档** ✓：Rust `regex` 是**线性时间、无回溯**的快路径 ✓，但**架构上不支持**
// look-around／反向引用 ✗ —— 而参照 `re` 支持 ✓（`Lib/textwrap.py:82` 的 `(?<=…)`／`(?=…)`
// 正卡在这一条上 ✗，`logging`（13 下游）／`concurrent.futures`／`traceback` 一族都压在它上面 ✓）
// ⇒ 用户 2026-10-16 拍板：快路径编译不过时退 `fancy-regex`（回溯引擎 ✓）。
// **一处真相**：编译只经 `build_engine` ✓、匹配产出只经 `Engine::captures*` ✓
// ⇒ span／group／findall／finditer／split／sub **两条引擎走同一条管线** ✓（口径天然一致 ✓）。

/// 编译好的引擎 ✓（`Fast` ＝ `regex` 快路径 ✓；`Fancy` ＝ `fancy-regex` 回溯路径 ✓）。
#[derive(Clone)]
pub(crate) enum Engine {
    Fast(regex::Regex),
    Fancy(fancy_regex::Regex),
}

/// 一次匹配的**全部组**跨度（**字节**下标 ✓；未匹配的组写 `None` ✓）—— 两档引擎共用的中间形状 ✓。
pub(crate) type GroupSpans = Vec<Option<(usize, usize)>>;

/// `regex` 一档的取跨度 ✓。
pub(crate) fn spans_fast(captures: regex::Captures<'_>) -> GroupSpans {
    captures.iter().map(|group| group.map(|found| (found.start(), found.end()))).collect()
}

/// `fancy-regex` 一档的取跨度 ✓（同序、同长 ✓ —— 第 0 项是整体 ✓）。
pub(crate) fn spans_fancy(captures: fancy_regex::Captures<'_, str>) -> GroupSpans {
    captures.iter().map(|group| group.map(|found| (found.start(), found.end()))).collect()
}

impl Engine {
    /// 从**字节**偏移 `start` 起找**首个**匹配的全部组跨度 ✓（`None` ⇒ 没匹配到 ✓；
    /// `Err` ⇒ 回溯引擎**运行期**报错 ✓ —— 快路径不产生这一档 ✓）。
    ///
    /// **为什么用引擎自己的 pos 接口** ✓（task-17 第 2 轮真 bug 修 ✗）：切片窗口会把 `pos` **之前**
    /// 的上下文一起切掉 ✗ ⇒ `^`／`\b`／look-behind 全错 ✓（实测 `(?<=a)b` 对 `"xabxa"` 的
    /// `search(…, 2)` ⇒ 参照 `(2,3)` ✓ 而切片法 `None` ✗）。两条边都**按整串上下文**解释起点 ✓
    /// （`regex::captures_at` ✓／`fancy_regex::captures_from_pos` ✓，`\A` 仍只在 `start == 0` 命中 ✓）。
    pub(crate) fn  captures_from(&self, haystack: &str, start: usize) -> Result<Option<GroupSpans>, String> {
        match self {
            Engine::Fast(built) => Ok(built.captures_at(haystack, start).map(spans_fast)),
            Engine::Fancy(built) => built
                .captures_from_pos(haystack, start)
                .map(|found| found.map(spans_fancy))
                .map_err(|error| error.to_string()),
        }
    }

    /// 从 `start` 起**逐个**产出非重叠匹配 ✓（`findall`／`finditer`／`split`／`sub` 共用 ✓）。
    ///
    /// 空匹配**前进一个字符** ✓、到**句尾就停** ✓（否则句尾空匹配会无限重复 ✗）—— 与参照同口径 ✓
    /// （实测 `z*` 对 `"ab"` ⇒ `['', '', '']` ✓、`''` 对 `"abc"` 的 `search(pos=10)` ⇒ `(3,3)` ✓）。
    /// **两档同一条游标** ✓ ⇒ 不再依赖各自迭代器的空匹配推进口径 ✓。
    pub(crate) fn  scan_from(&self, haystack: &str, start: usize) -> Result<Vec<GroupSpans>, String> {
        let mut all = Vec::new();
        let mut cursor = start;
        loop {
            let Some(spans) = self.captures_from(haystack, cursor)? else { break };
            let (whole_start, whole_end) = spans[0].expect("第 0 组一定有");
            all.push(spans);
            if whole_end > whole_start {
                cursor = whole_end;
            } else if whole_end >= haystack.len() {
                break;
            } else {
                cursor = next_char_boundary(haystack, whole_end);
            }
        }
        Ok(all)
    }

    /// 组数（**含第 0 组** ✓ —— `findall` 判"有无捕获组"用 ✓，两档同口径 ✓）。
    pub(crate) fn  captures_len(&self) -> usize {
        match self {
            Engine::Fast(built) => built.captures_len(),
            Engine::Fancy(built) => built.captures_len(),
        }
    }
}

/// **字符**下标 ⇒ **字节**偏移 ✓（引擎一律收字节 ✓；下标必在字符边界上 ✓）。
pub(crate) fn char_to_byte(text: &str, index: i64) -> usize {
    let target = usize::try_from(index).unwrap_or(usize::MAX);
    text.char_indices().nth(target).map(|(byte, _)| byte).unwrap_or(text.len())
}

/// 下一个**字符边界**（空匹配前进用 ✓；已在末尾就回末尾 ✓）。
pub(crate) fn next_char_boundary(text: &str, byte: usize) -> usize {
    let mut next = byte + 1;
    while next < text.len() && !text.is_char_boundary(next) {
        next += 1;
    }
    next
}

/// **唯一的编译入口** ✓：`regex` 先试 ✓；失败（look-around／反向引用等它**不支持**的构造 ✗）
/// 才退 `fancy-regex` ✓。两档的 flags 口径一字不差 ✓（VERBOSE 已由调用方**自己剥** ✓）。
///
/// **报错口径** ✓：快路径失败**不**直接报 ✗ —— 因为 `\1`／`(?<=…)` 这些**参照合法**的构造
/// 正是要退回溯引擎的 ✓；两档都编译不过时才把**回溯引擎**的报错交出去 ✓。
pub(crate) fn build_engine(normalized: &str, flags: i64) -> Result<Engine, String> {
    if let Ok(built) = regex::RegexBuilder::new(normalized)
        .case_insensitive(flags & SRE_FLAG_IGNORECASE != 0)
        .multi_line(flags & SRE_FLAG_MULTILINE != 0)
        .dot_matches_new_line(flags & SRE_FLAG_DOTALL != 0)
        .ignore_whitespace(false)
        .build()
    {
        return Ok(Engine::Fast(built));
    }
    fancy_regex::RegexBuilder::new(normalized)
        .case_insensitive(flags & SRE_FLAG_IGNORECASE != 0)
        .multi_line(flags & SRE_FLAG_MULTILINE != 0)
        .dot_matches_new_line(flags & SRE_FLAG_DOTALL != 0)
        .ignore_whitespace(false)
        .build()
        .map(Engine::Fancy)
        .map_err(|error| error.to_string())
}

/// **编译引擎缓存的键**：`"<flags>\u{1f}<规范化模式>"` ✓（flags 与模式之间用 `U+001F`，
/// 正则源码里不可能出现的控制字符 ⇒ 拆分无歧义 ✓）。
pub(crate) const ENGINE_KEY_SEPARATOR: char = '\u{1f}';

/// **引擎缓存上限**（条）。取参照 `Lib/re/__init__.py` 的 `_MAXCACHE`（512 ✓）同量级：
/// 缓存无限长会把"编过的每个模式"永久钉在进程里；512 条覆盖 `Lib/` 的热模式 ✓。
pub(crate) const ENGINE_CACHE_LIMIT: usize = 512;

/// **已编译引擎的缓存** —— 本文件**唯一**剩下的进程级结构，且它是**纯值缓存**（不是实例状态）：
///
/// - 键是**规范化模式串 ＋ flags**（都是 `str`／`int` 的纯值 ✓），值是**不可变**的 [`Engine`] ✓；
/// - **不含任何 Python 对象、类型指针或 `Instance` 指针** ⇒ 跨实例共享**在语义上不可观察**
///   （同源同 flags 编出来的引擎本来就该是同一个函数 ✓）⇒ 不可能再出现"第二个实例拿到第一个
///   实例的 `re.Pattern` 类型"那一类串对象 ✗；
/// - 有界（`ENGINE_CACHE_LIMIT`，FIFO 淘汰 ✓）⇒ 不会随编译次数无限增长 ✓（旧实现
///   `REGISTRY: Vec<Engine>` 是**无界**的 ✓）。
///
/// 为什么不能像另外三张表那样放进对象自身 ✗：`regex`／`fancy-regex` 的引擎是 **Rust 载荷**
/// （无对应 Python 对象），而 `pyawa-stdlib` 是 `#![forbid(unsafe_code)]`、core 也没有"按
/// 对象读写不透明载荷"的安全接口 ⇒ 本 crate 无法把引擎挂到 `re.Pattern` 实例上 ✓ —— 这是
/// **如实的技术边界**，不是把实例状态留在了全局 ✓（表里的东西与实例身份无关 ✓）。
pub(crate) static ENGINE_CACHE: Mutex<Option<EngineCache>> = Mutex::new(None);

/// 引擎缓存本体（`Option` 只是为了让 `static` 能 `const` 初始化 —— `HashMap::new` 不是 `const`）。
#[derive(Default)]
pub(crate) struct EngineCache {
    pub(crate) entries: std::collections::HashMap<String, Engine>,
    /// 插入顺序（FIFO 淘汰用 ✓；命中不改变顺序 —— 简单、可预期 ✓）。
    pub(crate) order: std::collections::VecDeque<String>,
}

impl EngineCache {
    /// 取引擎（命中 ✓）或编译并缓存（未命中／被淘汰 ✓）。
    ///
    /// **淘汰后仍可用** ✓：键里带着"规范化模式 ＋ flags"两个纯值 ⇒ 回退到**重新编译**即可
    /// （同源同 flags 编出来的引擎与缓存里那份等价 ✓）⇒ 淘汰只是性能事件，不是正确性事件 ✓。
    pub(crate) fn  engine(&mut self, key: &str) -> Result<Engine, String> {
        if let Some(found) = self.entries.get(key) {
            return Ok(found.clone());
        }
        let (flags, normalized) = key
            .split_once(ENGINE_KEY_SEPARATOR)
            .ok_or_else(|| "坏掉的引擎键（缺 flags 分隔符）".to_owned())?;
        let flags: i64 = flags.parse().map_err(|_| "坏掉的引擎键（flags 不是整数）".to_owned())?;
        let built = build_engine(normalized, flags)?;
        while self.entries.len() >= ENGINE_CACHE_LIMIT {
            let Some(oldest) = self.order.pop_front() else { break };
            self.entries.remove(&oldest);
        }
        self.entries.insert(key.to_owned(), built.clone());
        self.order.push_back(key.to_owned());
        Ok(built)
    }
}

/// 规范化模式 ＋ flags ⇒ 引擎缓存的键 ✓。
pub(crate) fn engine_key(normalized: &str, flags: i64) -> String {
    let mut key = String::with_capacity(normalized.len() + 12);
    key.push_str(&flags.to_string());
    key.push(ENGINE_KEY_SEPARATOR);
    key.push_str(normalized);
    key
}

/// 按引擎键取引擎（未命中 ⇒ 编译并缓存 ✓）；编译错误报 `ValueError`（与旧 `build_engine`
/// 调用点同一档 ✓）。
pub(crate) fn engine_for_key(instance: &Instance, key: &str) -> Result<Engine, ExecError> {
    let built = {
        let mut table = ENGINE_CACHE
            .lock()
            .map_err(|_| instance.raise_builtin_error("RuntimeError", "引擎缓存被毒化"))?;
        let cache = table.get_or_insert_with(EngineCache::default);
        cache.engine(key)
    };
    built.map_err(|error| instance.raise_builtin_error("ValueError", &error))
}

/// 把参照里合法、Rust `regex` 里**非法**的**字符类开头 `]`** 规范化 ✓（第 722 轮 ✓）。
///
/// 参照（以及 POSIX）把紧跟在 `[`（或 `[^`）后面的 `]` 当**字面量** ✓；Rust 的 `regex`
/// 直接报 `unclosed character class` ✗ —— `Lib/email/utils.py:34` 的
/// `special = re.compile(r'[][\\()<>@,:;".]')` 正是它 ✓（`urllib.parse` 落地后
/// `email.utils` 就卡在这一行 ✓）。
/// 做法：`[`／`[^` 之后紧跟 `]` 时补一个反斜杠 ✓（`\]` 在字符类里合法 ✓），
/// 并**让类继续开着** ✓（那个 `]` 不是收尾括号 ✓）。
pub(crate) fn normalize_character_classes(pattern: &str) -> String {
    let characters: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let mut index = 0usize;
    let mut in_class = false;
    while index < characters.len() {
        let character = characters[index];
        // **八进制转义**要翻译 ✓（第 722 轮）：参照认 `\041`（＝ `!` ✓，`Lib/email/header.py:48`
        // 的 `re.compile(r'[\041-\176]+:$')` 正是它 ✗），Rust 的 `regex` 把 `\0` 当**反向引用**
        // 报 `backreferences are not supported` ✗。规则照参照：`\0` 开头最多再两位八进制，
        // **或**恰好三位八进制（首位 1–7 ✓）；其余 `\1`–`\99` 是**组引用** ⇒ 原样留着 ✓（如实报错 ✓）。
        if character == '\\' {
            let mut digits = 0usize;
            while digits < 3
                && matches!(characters.get(index + 1 + digits), Some(c) if ('0'..='7').contains(c))
            {
                digits += 1;
            }
            let first_is_zero = characters.get(index + 1) == Some(&'0');
            if digits > 0 && (first_is_zero || digits == 3) {
                let text: String = characters[index + 1..index + 1 + digits].iter().collect();
                let value = u32::from_str_radix(&text, 8).unwrap_or(0);
                // 参照对 > 0o377 有专门报错 ✗ ⇒ 原样留着（让 `regex` 如实报错 ✓，不静默截断 ✓）。
                if value <= 0xFF {
                    out.push_str(&format!("\\x{value:02x}"));
                    index += 1 + digits;
                    continue;
                }
            }
            // **类内的 `\b`／`\a`／`\v`** ✓（第 722 轮）：参照在字符类里把它们当**控制字符**
            // （`\b` ＝ 退格 `0x08` ✓、`\a` ＝ 铃 `0x07` ✓、`\v` ＝ 垂直制表 `0x0B` ✓），
            // 而 Rust 的 `regex` 把 `\b` 当**词边界** ⇒ 类内直接报
            // `invalid escape sequence found in character class` ✗
            //（`Lib/json/encoder.py:18` 的 `re.compile(r'[\x00-\x1f\\"\b\f\n\r\t]')` 正是它 ✗）。
            // ⇒ 类内一律改写成 `\xNN` ✓。
            if in_class {
                if let Some(next) = characters.get(index + 1).copied() {
                    let replacement = match next {
                        'b' => Some(0x08u32),
                        'a' => Some(0x07u32),
                        'v' => Some(0x0Bu32),
                        _ => None,
                    };
                    if let Some(code) = replacement {
                        out.push_str(&format!("\\x{code:02x}"));
                        index += 2;
                        continue;
                    }
                }
            }
            // 其余转义序列**整段**照抄 ✓（`\]`／`\\` 一类不能被当成类边界 ✓）。
            out.push('\\');
            if let Some(next) = characters.get(index + 1) {
                out.push(*next);
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if !in_class && character == '[' {
            in_class = true;
            out.push('[');
            index += 1;
            if characters.get(index) == Some(&'^') {
                out.push('^');
                index += 1;
            }
            // 开头的 `]` 是**字面量** ✓：转义它、**不**收类 ✓。
            if characters.get(index) == Some(&']') {
                out.push('\\');
                out.push(']');
                index += 1;
            }
            continue;
        }
        if in_class && character == ']' {
            in_class = false;
        }
        // 类里的 `[` 参照当**字面量** ✓、Rust 的 `regex` 不接受未转义写法 ✗ ⇒ 转义 ✓
        // （`[][a]` 规范化后仍是 `[\]` ＋ `[a]`，内层那个 `[` 正是这种 ✓）。
        if in_class && character == '[' {
            out.push('\\');
            out.push('[');
            index += 1;
            continue;
        }
        out.push(character);
        index += 1;
    }
    out
}

/// SRE 的几个位（取自 `re/_constants.py` ✓，与参照同值 ✓）。
pub(crate) const SRE_FLAG_IGNORECASE: i64 = 2;
pub(crate) const SRE_FLAG_MULTILINE: i64 = 8;
pub(crate) const SRE_FLAG_DOTALL: i64 = 16;
pub(crate) const SRE_FLAG_VERBOSE: i64 = 64;

/// **`re.VERBOSE` 的空白剥离** ✓（第 722 轮真 bug 修 ✗）：参照的 `VERBOSE` **不**剥**字符类里**的空白 ✓
/// （`re.compile(r'[ \t\n\r]*', re.VERBOSE)` 里的空格仍是字面量 ✓），而 Rust 的
/// `ignore_whitespace(true)` 把类里的空白也吞掉 ✗ ⇒ `Lib/json/decoder.py:132` 的
/// `WHITESPACE = re.compile(r'[ \t\n\r]*', FLAGS)`（`FLAGS` 含 `re.VERBOSE` ✓）变成零宽匹配 ✓
/// ⇒ `JSONObject` 在多键对象上误报 `Expecting property name enclosed in double quotes` ✗
///（实测 `json.loads('{"a": 1, "b": 2}')` ✓）。做法：**自己剥** —— 类外剥空白与 `#` 注释、
/// 类内（含转义）原样 ✓ —— 再把 `ignore_whitespace` 关掉 ✓。
pub(crate) fn strip_verbose_whitespace(pattern: &str) -> String {
    let characters: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let mut index = 0usize;
    let mut in_class = false;
    while index < characters.len() {
        let character = characters[index];
        // 转义序列整段保留 ✓（`\ ` 那个空格是**字面量** ✓、`\#` 同理 ✓）。
        if character == '\\' {
            out.push('\\');
            if let Some(next) = characters.get(index + 1) {
                out.push(*next);
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if !in_class {
            if character.is_whitespace() {
                index += 1;
                continue;
            }
            if character == '#' {
                while index < characters.len() && characters[index] != '\n' {
                    index += 1;
                }
                continue;
            }
        }
        if character == '[' && !in_class {
            in_class = true;
        } else if character == ']' && in_class {
            in_class = false;
        }
        out.push(character);
        index += 1;
    }
    out
}

/// `compile_raw(pattern, flags) -> key` ✓：**直接编译 `pattern` 源串**（忽略 `_compiler` 给的 SRE 字节码 ✓）。
///
/// **返回纯值引擎键**（`str`：`"<flags>\u{1f}<规范化模式>"`）—— 不是进程级 `REGISTRY` 的下标 ✓
/// （task-10 删表：同进程两个实例不再共用一张模式表 ✓）。键自带还原信息 ⇒ `match_raw` 即使
/// 遇到缓存淘汰也能**重新编译**出等价引擎 ✓（见 [`EngineCache::engine`]）。
pub(crate) fn compile_raw_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(pattern_object) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "compile_raw: 第一个实参要是 str"));
    };
    let (pattern, _is_bytes) = pattern_source(instance, pattern_object)?;
    let flags = args.get(1).and_then(|value| instance.int_value(*value)).unwrap_or(0);
    // **字符类规范化** ✓（第 722 轮）：`[]…]` 那种开头 `]` 参照当字面量 ✓、Rust 的 `regex` 不接受 ✗。
    let normalized = normalize_character_classes(&pattern);
    // **VERBOSE 自己剥** ✓（第 722 轮）：Rust 的 `ignore_whitespace` 会连**类内**空白一起吞 ✗。
    let normalized = if flags & SRE_FLAG_VERBOSE != 0 {
        strip_verbose_whitespace(&normalized)
    } else {
        normalized
    };
    let key = engine_key(&normalized, flags);
    // **立刻编译**：编译错误与旧口径同一时点抛出（`ValueError` ✓），不是等 `match_raw` 才报 ✓。
    let _ = engine_for_key(instance, &key)?;
    Ok(instance.new_str(&key))
}


/// 字节偏移 ⇒ **字符**偏移 ✓（参照 `re` 的 `span()` 口径 ✓；第 580 轮）。
///
/// `regex` crate 报的是**字节**下标 ✓（UTF-8 下与非 ASCII 字符数不等 ✗），
/// 而 Python 的 `re` 一律用**字符**下标 ✓ ⇒ 必须换算 ✓，否则 `"αβγ"` 上的
/// `span()` 会给出 `6` 而参照给 `3` ✓。
pub(crate) fn char_offset(text: &str, byte: usize) -> i64 {
    match text.get(..byte) {
        Some(prefix) => prefix.chars().count() as i64,
        // 理论上到不了（regex 的边界必在字符边界 ✓）；真到了就取"不超过它的字符数" ✓
        None => text
            .char_indices()
            .take_while(|(index, _)| *index < byte)
            .count() as i64,
    }
}

/// `match_raw(key, string, kind) -> "s,e;g1s,g1e;…" | None` ✓（未匹配的分组写 `-1,-1` ✓）。
/// `key` 是 `compile_raw` 交回的**纯值引擎键** ✓；`kind`：`match`（锚头 ✓）／`fullmatch`（锚头尾 ✓）／
/// `search`（任意位置 ✓）。
pub(crate) fn match_raw_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(key) = args.first().and_then(|value| instance.text_of(*value)).map(str::to_owned) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "match_raw: 第一个实参要是 compile_raw 交回的引擎键（str）",
        ));
    };
    let Some(text) = args.get(1).and_then(|value| instance.text_of(*value)) else {
        return Err(instance.raise_builtin_error("TypeError", "match_raw: 第二个实参要是 str"));
    };
    let kind = args
        .get(2)
        .and_then(|value| instance.text_of(*value))
        .unwrap_or("search");
    let built = engine_for_key(instance, &key)?;
    let caps = built
        .captures_from(text, 0)
        .map_err(|error| instance.raise_builtin_error("ValueError", &error))?;
    let matched = caps.filter(|spans| {
        let whole = spans[0].expect("第 0 组一定有");
        match kind {
            "match" => whole.0 == 0,
            "fullmatch" => whole.0 == 0 && whole.1 == text.len(),
            _ => true,
        }
    });
    let Some(caps) = matched else {
        return Ok(instance.retain(instance.singletons().none()));
    };
    // **字符偏移**（第 580 轮真 bug 修 ✓）：`regex` crate 给的是**字节**偏移 ✗，
    // 而参照 `re` 的 `span()`／`start()`／`end()` 全是**字符**偏移 ✓ ⇒ 非 ASCII 会整片错位 ✓
    // （实测：`\w+` 对 `"αβγ δ"` ⇒ 参照 `(0,3)`／我们旧码 `(0,6)` ✗）。
    // **两档引擎同口径** ✓（task-17）：中间形状都是**字节**跨度 ✓ ⇒ 换算只写这一处 ✓。
    let mut rendered = String::new();
    for (index, group) in caps.iter().enumerate() {
        if index > 0 {
            rendered.push(';');
        }
        match group {
            Some((start, end)) => rendered.push_str(&format!(
                "{},{}",
                char_offset(text, *start),
                char_offset(text, *end)
            )),
            None => rendered.push_str("-1,-1"),
        }
    }
    Ok(instance.new_str(&rendered))
}


// ==== `re.Pattern`／`re.Match`（第 582 轮 ✓）====================================================
//
// **为什么在 Rust 侧** ✓：`SPEC-c-modules.md:470` 写明「`_sre`（`re` 没有纯 Python 备份）必须用 Rust 重写」✓
// ⇒ 两个类与它们的方法都建在这里 ✓，**仍然不新增载荷类型** ✗：数据放在**对象自己的实例属性字典**里
// （每实例 ✓ —— task-10 起；先前是按对象地址索引的进程级静态表 ✗，见"状态归属"一节 ✓）。
//
// **如实范围** ✗（本轮的先落面）：Pattern 先给 `match`／`search`／`fullmatch` ✓、Match 先给
// `span`／`start`／`end` ✓；`group`／`groups`／`groupdict`／`findall`／`finditer`／`split`／`sub`／`subn`
// 与 `_sre.template` 随后补 ✓（`re` 要全了才算通 ✓）。`pos`／`endpos` 实参暂按"不切片"处理 ✗（随后补 ✓）。
// 状态随对象释放 ⇒ 不再有"表项不回收"的问题 ✓（task-10 ✓）。

/// `re.Pattern` 的方法表 ✓（`re/__init__.py` 至少要 `match/search/fullmatch` ✓，其余随后补 ✓）。
pub(crate) const PATTERN_METHODS: &[(&str, NativeFn)] = &[
    ("match", pattern_match_native as NativeFn),
    ("search", pattern_search_native as NativeFn),
    ("fullmatch", pattern_fullmatch_native as NativeFn),
    ("findall", pattern_findall_native as NativeFn),
    ("finditer", pattern_finditer_native as NativeFn),
    ("split", pattern_split_native as NativeFn),
    ("sub", pattern_sub_native as NativeFn),
    ("subn", pattern_subn_native as NativeFn),
];

/// `re.Match` 的方法表 ✓（本轮先 `span/start/end` ✓，`group/groups` 随后补 ✓）。
pub(crate) const MATCH_METHODS: &[(&str, NativeFn)] = &[
    ("span", match_span_native as NativeFn),
    ("start", match_start_native as NativeFn),
    ("end", match_end_native as NativeFn),
    ("group", match_group_native as NativeFn),
    ("groups", match_groups_native as NativeFn),
    ("groupdict", match_groupdict_native as NativeFn),
    ("expand", match_expand_native as NativeFn),
    // **`m[g]`**（round 131，PEP 里 `Match.__getitem__` 是公开协议 ✓）：与 `m.group(g)` 同口径 ✓。
    ("__getitem__", match_getitem_native as NativeFn),
    ("__repr__", match_repr_native as NativeFn),
    // 参照里 `str(m) == repr(m)` ✓（`object.__str__` 回落到 `__repr__` ✓）——我们的回落没走这条路 ✗
    // ⇒ 两个名字挂**同一个原生** ✓（一处真相 ✓，不为 `print` 另写一份 ✓）。
    ("__str__", match_repr_native as NativeFn),
];

// ==== 状态归属（task-10：`_sre` 的五张进程级表 → 每实例）=========================================
//
// **真 bug（先于 task-10 存在）** ✗：先前这里有三张**进程级** `static Mutex` 对象表
// （`PATTERNS`／`MATCHES`／`TEMPLATES`）、一张**类型对象地址**表（`CLASSES`）和一个**无界**引擎
// `REGISTRY`。同进程**第二个** `Instance` 首次编译正则时，`CLASSES` 会命中**第一个实例**的
// `re.Pattern` 类型（它的 MRO 指回第一个实例的 `object`）⇒ `call_callable` 无限递归／栈溢出 ✗。
//
// **一处真相** ✓：实例状态一律**挂在 Python 对象自身**（`re.Pattern`／`re.Match`／`_sre.Template`
// 的实例属性字典；类对象则由**本实例的类型注册表**管） ⇒ 随实例生死，跨实例天然不串 ✓：
//
// - `CLASSES` → 删表；`ensure_class` 走 `instance.type_named(name)`（每个实例各有自己的类型注册表 ✓）。
//   这与 `posix_module.rs` 的 `stat_result_type`（round 727 的同款修复 ✓）是**同一手法** ✓。
// - `PATTERNS` → 删表；引擎键／bytes 标志／`groupindex`／`groups` 都在 `re.Pattern` 的实例属性字典里 ✓
//   （`Engine` 是 Rust 载荷、进不了 Python 对象 ⇒ 只把**纯值键**放进对象，引擎本身走下面的纯值缓存 ✓）。
// - `MATCHES` → 删表；跨度在 `re.Match` 的隐藏属性里（`__pyawa_sre_spans__`），主语／模式对象本来就在
//   可见属性 `string`／`re` 里 ✓。
// - `TEMPLATES` → 删表；`_sre.Template` 本来就有一份可见属性 `_parsed`（`template_native` 写的 ✓）。
// - `REGISTRY` → 删表；`compile_raw` 现在返回**纯值引擎键**（`str`），`match_raw` 按该键从纯值缓存取引擎 ✓。
//
// **唯一保留的进程级结构**是 [`ENGINE_CACHE`]：它是**纯值缓存**（键／值都不含 Python 对象或实例
// 指针，有界 FIFO）⇒ 共享在语义上不可观察、也不可能串对象 ✓（理由与边界见该 `static` 的注释 ✓）。

/// `re.Pattern` 实例属性字典里的**引擎键**隐藏属性（纯值：`"<flags>\u{1f}<规范化模式>"`）。
/// 不在 `dir()`／`__all__` 的语义面里；可观察偏差只到 `vars(pattern)`（与 `_signal` 的隐藏键同款口径 ✓）。
pub(crate) const ENGINE_KEY_ATTRIBUTE: &str = "__pyawa_sre_engine_key__";

/// `re.Match` 实例属性字典里的**跨度表**隐藏属性（`list`，`[s0, e0, s1, e1, …]`，字符下标 ✓）。
pub(crate) const SPANS_ATTRIBUTE: &str = "__pyawa_sre_spans__";

/// 一个 `re.Pattern` 实例的取数结果（**借用**；对象活着 ⇒ 数据活着 ✓）。
pub(crate) struct PatternState {
    /// 该模式对象本身 ✓（`Match.re` 要用 ✓）。
    pub(crate) object: NonNull<Header>,
    /// 从纯值缓存取到的引擎（clone ✓）。
    pub(crate) engine: Engine,
    /// **bytes 模式** ✓（第 722 轮 ✓）：pattern 是 `bytes` ⇒ 主语也必须是 `bytes` ✓，
    /// 且所有产出（组文本／`findall`／`split`／`sub`）都交回 `bytes` ✓。
    pub(crate) is_bytes: bool,
}

/// 一次匹配的数据（**借用** `re.Match` 对象自己的属性；不另存旁表 ✓）。
pub(crate) struct MatchData {
    pub(crate) spans: Vec<(i64, i64)>,
    /// 原始主语对象（与 `Match.string` 是同一个对象 ✓，借用）。
    pub(crate) subject: NonNull<Header>,
    /// 对应 `re.Pattern` 对象（与 `Match.re` 是同一个对象 ✓，借用）——按名字取组用 ✓。
    pub(crate) pattern: NonNull<Header>,
    /// 本匹配来自 **bytes 模式** ✓ ⇒ `group()` 一族交回 `bytes` ✓。
    pub(crate) is_bytes: bool,
}

/// 取对象的**实例属性字典**（我们的 `Pattern`／`Match` 都是带内联字典的普通实例 ✓）。
pub(crate) fn instance_attributes(instance: &Instance, object: NonNull<Header>) -> Option<NonNull<Header>> {
    pyawa_core::mounted_instance_dict(instance, object)
}

/// 读 `re.Pattern` 的**引擎键**（借用 ⇒ 复制成 `String`，出锁后用 ✓）。
pub(crate) fn pattern_engine_key(instance: &Instance, pattern: NonNull<Header>) -> Option<String> {
    let attributes = instance_attributes(instance, pattern)?;
    let key = instance.dict_get(attributes, ENGINE_KEY_ATTRIBUTE)?;
    instance.text_of(key).map(str::to_owned)
}

/// 读 `re.Pattern` 的**bytes 标志**（由可见属性 `pattern` 的类型判定 ✓ —— 与 `pattern_source`
/// 收进来的两种载荷一一对应 ✓：`str` ⇒ Unicode 模式；`bytes` ⇒ bytes 模式）。
pub(crate) fn pattern_is_bytes(instance: &Instance, pattern: NonNull<Header>) -> bool {
    let Some(attributes) = instance_attributes(instance, pattern) else { return false };
    let Some(pattern_value) = instance.dict_get(attributes, "pattern") else { return false };
    instance.text_of(pattern_value).is_none() && instance.bytes_value(pattern_value).is_some()
}

/// 读 `re.Pattern` 的 `groupindex`（可见属性 `{名字: 组号}` ✓ —— `re/_compiler.py` 给的那份 ✓）。
pub(crate) fn pattern_groupindex(instance: &Instance, pattern: NonNull<Header>) -> Vec<(String, i64)> {
    let Some(attributes) = instance_attributes(instance, pattern) else { return Vec::new() };
    let Some(mapping) = instance.dict_get(attributes, "groupindex") else { return Vec::new() };
    instance
        .dict_entries(mapping)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(key, value)| Some((instance.text_of(key)?.to_owned(), instance.int_value(value)?)))
        .collect()
}

/// 取一个 `re.Pattern` 实例的取数结果（`bound` 是本实例 ✓）。
pub(crate) fn pattern_state(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
) -> Result<PatternState, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "需要 re.Pattern 实例"));
    };
    let Some(key) = pattern_engine_key(instance, this) else {
        return Err(instance.raise_builtin_error("TypeError", "不是已编译的 re.Pattern 实例"));
    };
    let engine = engine_for_key(instance, &key)?;
    Ok(PatternState { object: this, engine, is_bytes: pattern_is_bytes(instance, this) })
}

/// 建 `re.Pattern`／`re.Match`／`_sre.Template` 类（幂等 ✓，**每实例一份** ✓），方法挂进类命名空间 ✓。
///
/// **一处真相** ✓：类对象的登记／查找由**本实例的类型注册表**负责（`new_type` 的 `types_by_name`
/// 先登记者优先 ✓）⇒ 先 `type_named` 查、没有才建 ✓ —— 不再有进程级 `CLASSES` 表 ✗。
/// 类型被孤儿回收时（`Instance::reclaim_orphan_user_types` 会同步摘掉名字索引 ✓）这里会重建一个 ✓；
/// 反过来，只要还有活实例／`re` 模块的 `Pattern` 引用，类就不会被回收 ✓。
pub(crate) fn ensure_class(
    instance: &Instance,
    name: &'static str,
    methods: &[(&str, NativeFn)],
) -> Option<NonNull<Header>> {
    if let Some(existing) = instance.type_named(name) {
        return Some(existing.cast::<Header>());
    }
    let base = instance.type_named("object")?.cast::<Header>();
    let namespace = instance.new_dict();
    for (method_name, handler) in methods {
        let function = make_native(instance, method_name, *handler);
        instance.dict_set(namespace, method_name, function);
    }
    // 契约（`classes.rs:248-251`）：`build_class_from_parts` **吃掉**调用方那份 namespace ✓
    // ⇒ 刚建的 dict（rc=1 ✓）正是"自有的一份" ✓。
    let class = pyawa_core::build_class_from_parts(
        instance,
        name.to_owned(),
        vec![base],
        namespace,
        None,
    )
    .ok()?;
    Some(class)
}

/// 造一个类的实例（**不建**实例字典 —— 调用方给的那份 `attributes` 就是实例字典 ✓）。
pub(crate) fn new_instance_with(
    instance: &Instance,
    class_name: &str,
    attributes: NonNull<Header>,
) -> Option<NonNull<Header>> {
    let class = instance.type_named(class_name)?.cast::<Header>();
    let ty = class.cast::<pyawa_core::TypeObject>();
    let object = instance.alloc(pyawa_core::AttributeObject::new(
        ty,
        core::cell::RefCell::new(Some(attributes)),
    ));
    Some(object.into_raw().cast::<Header>())
}

/// **模式的源文本** ✓（第 722 轮 ✓）：`str` 直接用 ✓；`bytes` 按 **latin-1** 解码 ✓
/// （字节 ↔ `U+0000`–`U+00FF` 一一对应 ✓）并标记 bytes 模式 ✓ —— 产出交回 `bytes` 的判据就靠这个标记 ✓。
pub(crate) fn pattern_source(
    instance: &Instance,
    value: NonNull<Header>,
) -> Result<(String, bool), ExecError> {
    if let Some(text) = instance.text_of(value) {
        return Ok((text.to_owned(), false));
    }
    if let Some(bytes) = instance.bytes_value(value) {
        return Ok((decode_subject(bytes), true));
    }
    Err(instance.raise_builtin_error("TypeError", "第一个实参要是 str 或 bytes"))
}

/// **bytes ↔ latin-1 直通** ✓（第 722 轮 ✓）：字节 `0xNN` ↔ 字符 `U+00NN` 一一对应 ✓
/// ⇒ 解码后的**字符偏移就是字节偏移** ✓（跨度不用换算 ✓），且往返无损 ✓。
pub(crate) fn decode_subject(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| *byte as char).collect()
}

/// latin-1 文本 ⇒ 原字节 ✓（只对 [`decode_subject`] 解出来的文本用 ✓）。
pub(crate) fn encode_text(text: &str) -> Vec<u8> {
    text.chars().map(|character| character as u8).collect()
}

/// **孤立代理的安全映射**（round 107）：正则引擎只认合法 UTF-8 的 `String` ✗，而 `str` 允许
/// 孤立代理（WTF-8 表示 ✓）。做法：把代理码点 `U+D800..=U+DFFF` 映射到**私用平面 15 的哨兵**
/// `U+F0000..=U+F07FF`（合法标量、与常规文本几乎不会冲突 ✓），匹配完再逆映射回 WTF-8 ✓。
/// 长度不变（一个码点 ↔ 一个 `char` ✓）⇒ 匹配下标语义不受影响 ✓。
pub(crate) fn wtf8_to_sentinel_string(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for point in pyawa_core::wtf8::code_points(bytes) {
        let code = point.unwrap_or(0xFFFD);
        if (0xD800..=0xDFFF).contains(&code) {
            // 0xF0000 + (code - 0xD800) <= 0xF07FF 是合法标量 ✓。
            out.push(char::from_u32(0xF0000 + (code - 0xD800)).expect("私用平面码点合法"));
        } else {
            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
        }
    }
    out
}

