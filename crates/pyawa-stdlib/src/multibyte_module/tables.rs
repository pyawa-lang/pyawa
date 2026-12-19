// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub const NAME: &str = "_multibytecodec";

/// 编码名存在实例的**私有**属性里（参照的 codec 对象**没有**公开 `name` 属性 ✓ —— 别造一个）。
pub(crate) const CODEC_NAME_ATTRIBUTE: &str = "__pyawa_codec_name__";

/// 增量编解码器的缓冲（`getstate`／`setstate` 的载荷；编码侧是 `str`、解码侧是 `bytes`）。
pub(crate) const BUFFER_ATTRIBUTE: &str = "buffer";

/// 「没有第二个码位」的哨兵（解码结果最多 2 个码位：JIS X 0213 的组合字符）。
pub(crate) const NO_SECOND: u32 = u32::MAX;

/// 各族的生成表（生成路径见模块头）：`jp`＝JIS 族、`cn`＝GB 族、`tw`＝Big5 族、`kr`＝韩文族。
pub(crate) const JP_SOURCE: &str = include_str!("../codec_tables/jp.txt");
pub(crate) const CN_SOURCE: &str = include_str!("../codec_tables/cn.txt");
pub(crate) const TW_SOURCE: &str = include_str!("../codec_tables/tw.txt");
pub(crate) const KR_SOURCE: &str = include_str!("../codec_tables/kr.txt");

pub(crate) static JP_TABLES: OnceLock<Vec<CodecTable>> = OnceLock::new();
pub(crate) static CN_TABLES: OnceLock<Vec<CodecTable>> = OnceLock::new();
pub(crate) static TW_TABLES: OnceLock<Vec<CodecTable>> = OnceLock::new();
pub(crate) static KR_TABLES: OnceLock<Vec<CodecTable>> = OnceLock::new();

// ---- 表结构 -----------------------------------------------------------------------------------

/// 一个多字节编码的两张表（都从参照 dump；**不做反向推导**）。
pub(crate) struct CodecTable {
    /// 参照里的编码名（`cp932` 一族；错误文案与 `getcodec` 都用它）。
    pub(crate) name: &'static str,
    /// 编码方向：`(码位, 打包字节序列)`，按码位升序（二分查找）。
    pub(crate) encode: Vec<(u32, u128)>,
    /// 解码方向：`(打包字节序列, [码位1, 码位2])`，按键升序（二分查找）；`NO_SECOND` = 单码位。
    pub(crate) decode: Vec<(u128, [u32; 2])>,
    /// **两码位组合字符**的编码方向：键 `(码位1 << 32) | 码位2`，值同 `encode` 的打包（JIS X 0213）。
    pub(crate) encode_pairs: Vec<(u64, u128)>,
    /// 组合字符的**首码位**集合（增量编码器要把末尾这种字符留到下一段 ✓）。
    pub(crate) pair_starts: HashSet<u32>,
    /// **前缀状态 → 期望总字节数**（区分 `incomplete` 与 `illegal` 的结构信息；见生成脚本的 `X` 行）。
    pub(crate) expectations: HashMap<u128, usize>,
    /// **吸收态长前缀 → 期望总字节数**（`L` 行；`euc_kr` 的谚文 8 字节分解）：命中时引擎
    /// **一步跳到总长**再查表（不逐层展开 —— 那会指数爆炸 ✓）。
    pub(crate) long_prefixes: HashMap<u128, usize>,
    /// 最长字节序列长度。
    pub(crate) max_sequence: usize,
}

/// 打包一条字节序列成**带长度标记**的 `u128`（长度在最高 8 位 ⇒ 字典序 = 先长度后字节序 ✓）。
pub(crate) fn pack_key(sequence: &[u8]) -> u128 {
    let mut bytes: u128 = 0;
    for byte in sequence {
        bytes = (bytes << 8) | u128::from(*byte);
    }
    ((sequence.len() as u128) << 120) | bytes
}

/// 打包编码方向的值（`(长度 << 120) | 字节`；`euc_kr` 最长 **8** 字节 ⇒ 用 `u128` ✓）。
pub(crate) fn pack_encoded(sequence: &[u8]) -> u128 {
    let mut bytes: u128 = 0;
    for byte in sequence {
        bytes = (bytes << 8) | u128::from(*byte);
    }
    ((sequence.len() as u128) << 120) | bytes
}

/// 解开编码方向的值（**新分配**；`Vec` 只为返回形态统一，长度 ≤ 14）。
pub(crate) fn unpack_encoded(value: u128) -> Vec<u8> {
    let length = (value >> 120) as usize;
    let mut out = Vec::with_capacity(length);
    for position in (0..length).rev() {
        out.push(((value >> (8 * position)) & 0xFF) as u8);
    }
    out
}

pub(crate) fn parse_hex(text: &str) -> Option<u64> {
    u64::from_str_radix(text, 16).ok()
}

pub(crate) fn parse_hex_bytes(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    for index in (0..text.len()).step_by(2) {
        out.push(u8::from_str_radix(&text[index..index + 2], 16).ok()?);
    }
    Some(out)
}

/// 收尾一张表（算前缀集合与最大长度）。
pub(crate) fn finish_table(
    name: &'static str,
    encode: Vec<(u32, u128)>,
    decode: Vec<(u128, [u32; 2])>,
    encode_pairs: Vec<(u64, u128)>,
    expectations: HashMap<u128, usize>,
    long_prefixes: HashMap<u128, usize>,
) -> CodecTable {
    let mut max_sequence = 0usize;
    for (key, _) in &decode {
        max_sequence = max_sequence.max((*key >> 120) as usize);
    }
    let mut pair_starts: HashSet<u32> = HashSet::new();
    for (key, _) in &encode_pairs {
        pair_starts.insert((*key >> 32) as u32);
    }
    CodecTable {
        name,
        encode,
        decode,
        encode_pairs,
        pair_starts,
        expectations,
        long_prefixes,
        max_sequence,
    }
}

/// 解析生成的数据文件（格式见 `tools/gen_codec_tables.py` 模块 doc）。
///
/// 生成物**不可能**有语法错 ⇒ 这里的 `expect` 是"生成物与解析器版本一致"的自检（改格式必须两边一起改）。
pub(crate) fn parse_tables(source: &'static str) -> Vec<CodecTable> {
    let mut tables: Vec<CodecTable> = Vec::new();
    let mut encode: Vec<(u32, u128)> = Vec::new();
    let mut decode: Vec<(u128, [u32; 2])> = Vec::new();
    let mut encode_pairs: Vec<(u64, u128)> = Vec::new();
    let mut expectations: HashMap<u128, usize> = HashMap::new();
    let mut long_prefixes: HashMap<u128, usize> = HashMap::new();
    let mut current: Option<&'static str> = None;
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("@ ") {
            if let Some(name) = current.take() {
                tables.push(finish_table(
                    name,
                    core::mem::take(&mut encode),
                    core::mem::take(&mut decode),
                    core::mem::take(&mut encode_pairs),
                    core::mem::take(&mut expectations),
                    core::mem::take(&mut long_prefixes),
                ));
            }
            current = Some(rest.trim());
            continue;
        }
        if let Some(rest) = line.strip_prefix("E ") {
            let mut fields = rest.split_whitespace();
            let codepoint = parse_hex(fields.next().expect("E 行缺码位"))
                .and_then(|value| u32::try_from(value).ok())
                .expect("E 行码位不是合法 u32");
            let sequence = parse_hex_bytes(fields.next().expect("E 行缺字节")).expect("E 行字节不是合法十六进制");
            encode.push((codepoint, pack_encoded(&sequence)));
            continue;
        }
        if let Some(rest) = line.strip_prefix("L ") {
            let mut fields = rest.split_whitespace();
            let prefix = parse_hex_bytes(fields.next().expect("L 行缺前缀")).expect("L 行前缀不是合法十六进制");
            let total = fields
                .next()
                .and_then(parse_hex)
                .and_then(|value| usize::try_from(value).ok())
                .expect("L 行缺期望长度");
            long_prefixes.insert(pack_key(&prefix), total);
            continue;
        }
        if let Some(rest) = line.strip_prefix("X ") {
            let mut fields = rest.split_whitespace();
            let prefix = parse_hex_bytes(fields.next().expect("X 行缺前缀")).expect("X 行前缀不是合法十六进制");
            let total = fields
                .next()
                .and_then(parse_hex)
                .and_then(|value| usize::try_from(value).ok())
                .expect("X 行缺期望长度");
            expectations.insert(pack_key(&prefix), total);
            continue;
        }
        if let Some(rest) = line.strip_prefix("P ") {
            let mut fields = rest.split_whitespace();
            let first = fields
                .next()
                .and_then(parse_hex)
                .and_then(|value| u32::try_from(value).ok())
                .expect("P 行缺第一个码位");
            let second = fields
                .next()
                .and_then(parse_hex)
                .and_then(|value| u32::try_from(value).ok())
                .expect("P 行缺第二个码位");
            let sequence = parse_hex_bytes(fields.next().expect("P 行缺字节")).expect("P 行字节不是合法十六进制");
            encode_pairs.push(((u64::from(first) << 32) | u64::from(second), pack_encoded(&sequence)));
            continue;
        }
        if let Some(rest) = line.strip_prefix("D ") {
            let mut fields = rest.split_whitespace();
            let sequence = parse_hex_bytes(fields.next().expect("D 行缺字节")).expect("D 行字节不是合法十六进制");
            let first = fields
                .next()
                .and_then(parse_hex)
                .and_then(|value| u32::try_from(value).ok())
                .expect("D 行缺第一个码位");
            let second = fields
                .next()
                .and_then(parse_hex)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(NO_SECOND);
            decode.push((pack_key(&sequence), [first, second]));
            continue;
        }
        panic!("生成表里有无法解析的行：{line}");
    }
    if let Some(name) = current.take() {
        tables.push(finish_table(
            name,
            encode,
            decode,
            encode_pairs,
            expectations,
            long_prefixes,
        ));
    }
    for table in &tables {
        debug_assert!(table.encode.is_sorted_by_key(|entry| entry.0));
        debug_assert!(table.decode.is_sorted_by_key(|entry| entry.0));
        debug_assert!(table.encode_pairs.is_sorted_by_key(|entry| entry.0));
    }
    tables
}

/// `_codecs_jp` 族的表（首次用到时解析一次）。
pub(crate) fn jp_tables() -> &'static Vec<CodecTable> {
    JP_TABLES.get_or_init(|| parse_tables(JP_SOURCE))
}

/// `_codecs_cn` 族的表（同上）。
pub(crate) fn cn_tables() -> &'static Vec<CodecTable> {
    CN_TABLES.get_or_init(|| parse_tables(CN_SOURCE))
}

/// `_codecs_tw` 族的表（同上）。
pub(crate) fn tw_tables() -> &'static Vec<CodecTable> {
    TW_TABLES.get_or_init(|| parse_tables(TW_SOURCE))
}

/// `_codecs_kr` 族的表（同上）。
pub(crate) fn kr_tables() -> &'static Vec<CodecTable> {
    KR_TABLES.get_or_init(|| parse_tables(KR_SOURCE))
}

/// 已落地**全部族**的表（跨族查；各族编码名不重名 ✓）。
pub(crate) fn all_tables() -> impl Iterator<Item = &'static CodecTable> {
    jp_tables()
        .iter()
        .chain(cn_tables().iter())
        .chain(tw_tables().iter())
        .chain(kr_tables().iter())
}

/// 按编码名取表：**跨族**查（各族的编码名不重名 ✓）；都没有 ⇒ `None`。
pub(crate) fn table_for(name: &str) -> Option<&'static CodecTable> {
    all_tables().find(|table| table.name == name)
}

/// 按**族**取表：照参照，`_codecs_tw.getcodec('gbk')` 必须报 `LookupError: no such codec is
/// supported.`（**不跨族** ✓ —— 参照每个 `_codecs_*` 只认自己那几张表）。
pub(crate) fn table_for_family(family: &str, name: &str) -> Option<&'static CodecTable> {
    let tables: &'static [CodecTable] = match family {
        "jp" => jp_tables(),
        "cn" => cn_tables(),
        "tw" => tw_tables(),
        "kr" => kr_tables(),
        _ => return None,
    };
    tables.iter().find(|table| table.name == name)
}

// ---- 编解码循环（状态机） ---------------------------------------------------------------------

/// 一个解码单元的判定结果。
pub(crate) enum DecodeStep {
    /// 命中一条映射（1~2 个码位）。
    Text { cps: [u32; 2], used: usize },
    /// 合法前缀但输入不够：`incomplete multibyte sequence`。
    Incomplete { end: usize },
    /// 当前字节开不出任何合法序列：`illegal multibyte sequence`。
    Illegal,
}

/// 在 `input[position..]` 上判定一个解码单元（**照参照的 C 解码器分型** ✓）。
///
/// `expectations` 给"这个前缀状态总共还要几个字节"：字节不够 ⇒ `incomplete`（`end` = 输入末尾），
/// 够但配不上 ⇒ `illegal`。只靠前缀集合会把 `euc_jp` 的 `b'\x8f\xa1'`（结构上要第 3 字节）
/// 错报成 `illegal` ✗ —— 所以由生成脚本探出 `X` 行，这里按它分型。
pub(crate) fn decode_step(table: &CodecTable, input: &[u8], position: usize) -> DecodeStep {
    let mut bytes: u128 = 0;
    for depth in 1..=table.max_sequence {
        if position + depth > input.len() {
            return DecodeStep::Incomplete { end: input.len() };
        }
        bytes = (bytes << 8) | u128::from(input[position + depth - 1]);
        let key = ((depth as u128) << 120) | bytes;
        if let Ok(index) = table.decode.binary_search_by_key(&key, |entry| entry.0) {
            return DecodeStep::Text {
                cps: table.decode[index].1,
                used: depth,
            };
        }
        // **吸收态长前缀**（`L` 行）：一步跳到总长再查表（`euc_kr` 的 8 字节谚文分解）✓。
        if let Some(expected) = table.long_prefixes.get(&key) {
            let expected = *expected;
            if position + expected > input.len() {
                return DecodeStep::Incomplete { end: input.len() };
            }
            let mut full = bytes;
            for offset in depth..expected {
                full = (full << 8) | u128::from(input[position + offset]);
            }
            let full_key = ((expected as u128) << 120) | full;
            if let Ok(index) = table.decode.binary_search_by_key(&full_key, |entry| entry.0) {
                return DecodeStep::Text {
                    cps: table.decode[index].1,
                    used: expected,
                };
            }
            return DecodeStep::Illegal;
        }
        let Some(expected) = table.expectations.get(&key) else {
            return DecodeStep::Illegal;
        };
        if position + *expected > input.len() {
            return DecodeStep::Incomplete { end: input.len() };
        }
        if depth >= *expected {
            return DecodeStep::Illegal;
        }
    }
    DecodeStep::Illegal
}

/// 解码错误的对象（**文案照参照**：单字节用 `byte 0x.. in position N`，多字节用 `bytes in position N-M`）。
pub(crate) fn decode_error(instance: &Instance, name: &str, input: &[u8], start: usize, end: usize, reason: &str) -> ExecError {
    let byte = input.get(start).copied().unwrap_or(0);
    let message = if end.saturating_sub(start) == 1 {
        format!("'{name}' codec can't decode byte 0x{byte:02x} in position {start}: {reason}")
    } else {
        format!(
            "'{name}' codec can't decode bytes in position {start}-{}: {reason}",
            end.saturating_sub(1)
        )
    };
    instance.raise_builtin_error("UnicodeDecodeError", &message)
}

/// 编码错误的对象（字符字面量照参照：BMP 用 `\uXXXX`、增补面用 `\UXXXXXXXX`，小写十六进制 ✓）。
pub(crate) fn encode_error(instance: &Instance, name: &str, codepoint: u32, position: usize) -> ExecError {
    // 参照的字符字面量分型（实测 ✓）：≤ 0xFF 用 `\xNN`（所以 `'¥'` 报 `'\xa5'`，不是 `'\u00a5'`）、
    // BMP 用 `\uNNNN`、增补面用 `\UNNNNNNNN`，全小写十六进制。
    let literal = if codepoint <= 0xFF {
        format!("\\x{codepoint:02x}")
    } else if codepoint <= 0xFFFF {
        format!("\\u{codepoint:04x}")
    } else {
        format!("\\U{codepoint:08x}")
    };
    instance.raise_builtin_error(
        "UnicodeEncodeError",
        &format!(
            "'{name}' codec can't encode character '{literal}' in position {position}: illegal multibyte sequence"
        ),
    )
}

/// `errors` 不是内建三条时：已注册的处理器如实报未接线，未注册的照参照报 `LookupError`。
pub(crate) fn error_handler_failure(instance: &Instance, codec: &str, handler: &str) -> ExecError {
    if known_error_handler(instance, handler) {
        instance.raise_builtin_error(
            "NotImplementedError",
            &format!(
                "`{codec}` codec 的 `{handler}` 错误处理器尚未接线（只认 strict／ignore／replace；自定义处理器要 \
                 UnicodeEncodeError／UnicodeDecodeError 的 object／start／end 结构化字段）"
            ),
        )
    } else {
        instance.raise_builtin_error(
            "LookupError",
            &format!("unknown error handler name '{handler}'"),
        )
    }
}

/// `_codecs` 模块的注册表里有没有这个错误处理器名（`codecs.register_error` 注册的都在那）。
pub(crate) fn known_error_handler(instance: &Instance, handler: &str) -> bool {
    let Some(modules) = instance.modules() else {
        return false;
    };
    let Some(module) = instance.dict_get(modules, "_codecs") else {
        return false;
    };
    let Some(namespace) = pyawa_core::mounted_instance_dict(instance, module) else {
        return false;
    };
    let Some(handlers) = instance.dict_get(namespace, "__pyawa_error_handlers__") else {
        return false;
    };
    instance.dict_get(handlers, handler).is_some()
}

/// 解码整段输入（P3-38 S3a：返回 **WTF-8 字节**；`errors` 含 `surrogateescape`／`surrogatepass` ✓）。
///
/// 口径（照参照 3.14.4 实测）：
/// - `surrogateescape`：非法／未完成的**每个字节**映射成 `U+DC00+byte`（`b'\\x81'` 截断 ⇒ `'\\udc81'`）✓；
/// - `surrogatepass`：多字节编解码器**不支持**该处理器 ⇒ 与 strict 同报 `UnicodeDecodeError` ✓；
/// - `ignore`／`replace` 不变（替换成一个 `U+FFFD`）✓。
pub(crate) fn decode_text(
    instance: &Instance,
    table: &CodecTable,
    input: &[u8],
    errors: &str,
    is_final: bool,
) -> Result<(Vec<u8>, usize, Option<usize>), ExecError> {
    let mut out: Vec<u8> = Vec::with_capacity(input.len());
    let mut position = 0usize;
    while position < input.len() {
        match decode_step(table, input, position) {
            DecodeStep::Text { cps, used } => {
                for codepoint in cps {
                    if codepoint == NO_SECOND {
                        continue;
                    }
                    pyawa_core::wtf8::encode_code_point(codepoint, &mut out)
                        .expect("表里的码点可编码");
                }
                position += used;
            }
            DecodeStep::Illegal => match errors {
                "strict" | "surrogatepass" => {
                    return Err(decode_error(
                        instance,
                        table.name,
                        input,
                        position,
                        position + 1,
                        "illegal multibyte sequence",
                    ))
                }
                "ignore" => position += 1,
                "replace" => {
                    pyawa_core::wtf8::encode_code_point(0xFFFD, &mut out)
                        .expect("U+FFFD 可编码");
                    position += 1;
                }
                "surrogateescape" => {
                    pyawa_core::wtf8::encode_code_point(
                        0xDC00 + u32::from(input[position]),
                        &mut out,
                    )
                    .expect("U+DC80..U+DCFF 在 WTF-8 范围内");
                    position += 1;
                }
                other => return Err(error_handler_failure(instance, table.name, other)),
            },
            DecodeStep::Incomplete { end } => {
                if !is_final {
                    // 增量解码：末尾的合法前缀**留着**，等下一段（与 `errors` 无关 —— 照参照 ✓）
                    return Ok((out, position, Some(position)));
                }
                match errors {
                    "strict" | "surrogatepass" => {
                        return Err(decode_error(
                            instance,
                            table.name,
                            input,
                            position,
                            end,
                            "incomplete multibyte sequence",
                        ))
                    }
                    "ignore" => position = end,
                    "replace" => {
                        pyawa_core::wtf8::encode_code_point(0xFFFD, &mut out)
                            .expect("U+FFFD 可编码");
                        position = end;
                    }
                    "surrogateescape" => {
                        for index in position..end {
                            pyawa_core::wtf8::encode_code_point(
                                0xDC00 + u32::from(input[index]),
                                &mut out,
                            )
                            .expect("U+DC80..U+DCFF 在 WTF-8 范围内");
                        }
                        position = end;
                    }
                    other => return Err(error_handler_failure(instance, table.name, other)),
                }
            }
        }
    }
    Ok((out, position, None))
}

/// 编码整段文本（P3-38 S3a：输入是 **WTF-8 字节**；`surrogateescape` 把 `U+DC80..=U+DCFF`
/// 还原成单字节；`surrogatepass` 对多字节编解码器**不支持** ⇒ 与 strict 同报 ✓）。
pub(crate) fn encode_text(
    instance: &Instance,
    table: &CodecTable,
    text: &[u8],
    errors: &str,
) -> Result<(Vec<u8>, usize), ExecError> {
    let points: Vec<u32> = pyawa_core::wtf8::code_points(text)
        .map(|point| point.expect("str 载荷必须是合法 WTF-8"))
        .collect();
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    let mut position = 0usize;
    while position < points.len() {
        // **两码位组合字符先试**（JIS X 0213；照参照：`'か' + '\u309a'` 合成一条序列 ✓）
        if let Some(second) = points.get(position + 1) {
            let key = (u64::from(points[position]) << 32) | u64::from(*second);
            if let Ok(index) = table
                .encode_pairs
                .binary_search_by_key(&key, |entry| entry.0)
            {
                out.extend_from_slice(&unpack_encoded(table.encode_pairs[index].1));
                position += 2;
                continue;
            }
        }
        let code = points[position];
        match table
            .encode
            .binary_search_by_key(&code, |entry| entry.0)
        {
            Ok(index) => out.extend_from_slice(&unpack_encoded(table.encode[index].1)),
            Err(_) => {
                if errors == "surrogateescape" && (0xDC80..=0xDCFF).contains(&code) {
                    out.push((code - 0xDC00) as u8);
                } else {
                    match errors {
                        // 多字节编解码器对 `surrogatepass` **不支持** ⇒ 与 strict 同报 ✓；
                        // `surrogateescape` 只救 `U+DC80..=U+DCFF`，其余照 strict ✓。
                        "strict" | "surrogatepass" | "surrogateescape" => {
                            return Err(encode_error(instance, table.name, code, position))
                        }
                        "ignore" => {}
                        "replace" => out.push(b'?'),
                        other => return Err(error_handler_failure(instance, table.name, other)),
                    }
                }
            }
        }
        position += 1;
    }
    Ok((out, points.len()))
}

// ---- 小工具（与其它模块同一做法） -------------------------------------------------------------

pub(crate) fn make_native(instance: &Instance, name: &str, handler: NativeFn) -> NonNull<Header> {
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

/// `self` 可能在 `bound`（属性通道）或 `args[0]`（建实例的隐式调用）——两条都接。
pub(crate) fn this_of<'a>(
    bound: Option<NonNull<Header>>,
    args: &'a [NonNull<Header>],
) -> Option<(NonNull<Header>, &'a [NonNull<Header>])> {
    match bound {
        Some(this) => Some((this, args)),
        None => args.split_first().map(|(first, rest)| (*first, rest)),
    }
}

/// 取实例上的私有编码名（MultibyteCodec 实例）。
pub(crate) fn codec_name_of(instance: &Instance, this: NonNull<Header>) -> Option<String> {
    instance
        .attribute_optional_of(this, CODEC_NAME_ATTRIBUTE)
        .ok()
        .flatten()
        .and_then(|value| instance.text_of(value).map(str::to_owned))
}

/// 取实例上的表（MultibyteCodec 实例 ⇒ 按私有编码名查表）。
pub(crate) fn codec_table_of(instance: &Instance, this: NonNull<Header>) -> Option<&'static CodecTable> {
    codec_name_of(instance, this).and_then(|name| table_for(&name))
}

/// `errors` 实参（位置或关键字；缺省／`None` ⇒ `"strict"`；照参照的类型文案 ✓）。
pub(crate) fn codec_errors_argument(
    instance: &Instance,
    positional: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    function: &str,
) -> Result<String, ExecError> {
    let mut errors: Option<NonNull<Header>> = positional.first().copied();
    if positional.len() > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "{function}() takes at most 2 arguments ({} given)",
                positional.len() + 1
            ),
        ));
    }
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else {
            return Err(instance.raise_builtin_error("TypeError", "keywords must be strings"));
        };
        if name == "errors" {
            if errors.is_some() {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("{function}() got multiple values for argument 'errors'"),
                ));
            }
            errors = Some(*value);
        } else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("{function}() got an unexpected keyword argument '{name}'"),
            ));
        }
    }
    match errors {
        None => Ok("strict".to_owned()),
        Some(value) if value == instance.singletons().none() => Ok("strict".to_owned()),
        Some(value) => match instance.text_value(value) {
            Some(text) => Ok(text),
            None => Err(instance.raise_builtin_error(
                "TypeError",
                &format!(
                    "{function}() argument 'errors' must be str, not {}",
                    instance.type_name(instance.type_of(value))
                ),
            )),
        },
    }
}

/// 编码实参：参照对**任意对象**先 `str(obj)` 再编码（不解对象类型 ⇒ `b'x'` 编成 `"b'x'"` ✓）。
///
/// **P3-38 S3a**：`str` 输入走 **WTF-8 字节**（可能含孤立代理；`text_value` 会取不到 ✗）；
/// 非 str 对象仍走 `str(obj)`（结果是合法 UTF-8）✓。
pub(crate) fn encode_input_bytes(instance: &Instance, value: NonNull<Header>) -> Result<Vec<u8>, ExecError> {
    if let Some(bytes) = instance.wtf8_of(value) {
        return Ok(bytes.to_vec());
    }
    instance.object_str(value).map(|text| text.into_bytes())
}

/// 解码实参：必须是 bytes-like（照参照 `TypeError: a bytes-like object is required, not '...'`）。
pub(crate) fn decode_input_bytes(instance: &Instance, value: NonNull<Header>) -> Result<Vec<u8>, ExecError> {
    instance.bytes_value(value).map(<[u8]>::to_vec).ok_or_else(|| {
        instance.raise_builtin_error(
            "TypeError",
            &format!(
                "a bytes-like object is required, not '{}'",
                instance.type_name(instance.type_of(value))
            ),
        )
    })
}

// ---- `MultibyteCodec`（`_codecs_jp.getcodec(...)` 交回的类型） ---------------------------------

/// `codec.encode(input, errors='strict')` ⇒ `(bytes, 消耗码位数)` ✓。
pub(crate) fn multibyte_encode_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "MultibyteCodec.encode 缺少 self"));
    };
    let Some(table) = codec_table_of(instance, this) else {
        return Err(instance.raise_builtin_error("LookupError", "no such codec is supported."));
    };
    let Some((input, rest)) = args.split_first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "encode() takes at least 1 argument (0 given)",
        ));
    };
    let errors = codec_errors_argument(instance, rest, kwargs, "encode")?;
    let text = encode_input_bytes(instance, *input)?;
    let (bytes, consumed) = encode_text(instance, table, &text, &errors)?;
    let value = instance.new_bytes(&bytes);
    Ok(instance.new_tuple(vec![value, instance.new_int(consumed as i64)]))
}

/// `codec.decode(input, errors='strict')` ⇒ `(str, 消耗字节数)` ✓。
pub(crate) fn multibyte_decode_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "MultibyteCodec.decode 缺少 self"));
    };
    let Some(table) = codec_table_of(instance, this) else {
        return Err(instance.raise_builtin_error("LookupError", "no such codec is supported."));
    };
    let Some((input, rest)) = args.split_first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "decode() takes at least 1 argument (0 given)",
        ));
    };
    let errors = codec_errors_argument(instance, rest, kwargs, "decode")?;
    let bytes = decode_input_bytes(instance, *input)?;
    let (text, consumed, _) = decode_text(instance, table, &bytes, &errors, true)?;
    let value = instance
        .new_str_wtf8(&text)
        .expect("解码产物必须是合法 WTF-8");
    Ok(instance.new_tuple(vec![value, instance.new_int(consumed as i64)]))
}

/// 建 `MultibyteCodec` 类（照 `_sre`／`_random` 的 `build_class_from_parts` 手法 ✓）。
pub(crate) fn build_multibyte_codec_class(instance: &Instance) -> Result<NonNull<Header>, ExecError> {
    let base = instance
        .type_named("object")
        .expect("object 在引导期已登记")
        .cast::<Header>();
    let class_namespace = instance.new_dict();
    for (name, handler) in [
        ("encode", multibyte_encode_native as NativeFn),
        ("decode", multibyte_decode_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(class_namespace, name, function);
    }
    pyawa_core::build_class_from_parts(
        instance,
        "MultibyteCodec".to_owned(),
        vec![base],
        class_namespace,
        None,
    )
}

/// **`getcodec(name)`** 的公共实现（各族入口见下面的 `getcodec_{jp,cn,tw,kr}_native`）✓。
/// `getcodec` 的**按族**实现（`family` 为 `""` ⇒ 跨族，仅供内部/诊断；各族模块走下面的包装）。
pub(crate) fn getcodec_in_family(
    instance: &Instance,
    family: &str,
    args: &[NonNull<Header>],
) -> Result<NonNull<Header>, ExecError> {
    let Some(value) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "getcodec() takes exactly one argument (0 given)",
        ));
    };
    let Some(name) = instance.text_value(value) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "getcodec() argument must be str, not {}",
                instance.type_name(instance.type_of(value))
            ),
        ));
    };
    let table = if family.is_empty() {
        table_for(&name)
    } else {
        table_for_family(family, &name)
    };
    let Some(table) = table else {
        return Err(instance.raise_builtin_error("LookupError", "no such codec is supported."));
    };
    let class = build_multibyte_codec_class(instance)?;
    let codec = pyawa_core::executor::call::call_value(instance, class, &[], &[])?;
    let name_value = instance.new_str(table.name);
    let _ = instance.set_attribute_value(codec, CODEC_NAME_ATTRIBUTE, name_value);
    Ok(codec)
}

