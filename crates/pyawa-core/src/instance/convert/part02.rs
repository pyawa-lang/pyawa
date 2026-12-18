// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **UTF-8 解码**（P3-38 S3a）：返回 **WTF-8 字节**与**消耗的字节数**。
///
/// 处理器口径（照参照 3.14.4 实测）：
/// - `surrogateescape`：**逐字节**把不可解码字节映射成 `U+DC00+byte`（`ED A0 80` ⇒
///   `\udced\udca0\udc80`，`C3` 截断 ⇒ `\udcc3`）✓；
/// - `surrogatepass`：只接**合法的 3 字节代理序列**（`ED A0..BF 80..BF`）；其余非法照 strict 报 ✓；
/// - `ignore`／`replace`：**逐字节**跳过／替换（`ED A0 80` ⇒ 3 个 `U+FFFD` ✓）；
/// - `final=false` 时**末尾截断**序列**留着**（返回已解部分与消耗数；`_codecs.utf_8_decode` 用）✓。
pub(crate) fn decode_utf8_builtin(
    instance: &Instance,
    value: &[u8],
    errors: &str,
    final_round: bool,
) -> Result<(Vec<u8>, usize), ExecError> {
    let mut out: Vec<u8> = Vec::with_capacity(value.len());
    let mut position = 0usize;
    while position < value.len() {
        match core::str::from_utf8(&value[position..]) {
            Ok(rest) => {
                out.extend_from_slice(rest.as_bytes());
                return Ok((out, value.len()));
            }
            Err(error) => {
                let valid = error.valid_up_to();
                if valid > 0 {
                    out.extend_from_slice(&value[position..position + valid]);
                    position += valid;
                    continue;
                }
                // `surrogatepass`：3 字节代理序列（WTF-8 的 ED A0..BF 80..BF）解成代理码点 ✓。
                if errors == "surrogatepass"
                    && value[position] == 0xED
                    && position + 2 < value.len()
                    && (0xA0..=0xBF).contains(&value[position + 1])
                    && (0x80..=0xBF).contains(&value[position + 2])
                {
                    let code = 0xD800
                        | (((u32::from(value[position + 1]) & 0x3F) << 6)
                            | (u32::from(value[position + 2]) & 0x3F));
                    crate::wtf8::encode_code_point(code, &mut out)
                        .expect("代理码点在 WTF-8 范围内");
                    position += 3;
                    continue;
                }
                let error_len = error.error_len();
                if error_len.is_none() && !final_round {
                    // 末尾截断：留给下一段（与 strict 无关 —— 参照的增量口径 ✓）。
                    return Ok((out, position));
                }
                // **错误单元的字节跨度**（照参照 3.14.4 实测）：
                // - 结构错（`Some(n)`）⇒ 一次跨 `n` 字节（`replace` 只吐**一个** U+FFFD、
                //   `ignore` 一次跳过这 n 字节 —— `b'\xe2\x82('` 的 replace ⇒ `'�('` ✓）；
                // - 末尾截断（`None`）⇒ 整段剩余前缀算**一个**错误单元（`b'ab\xe3\x81'` ⇒ `'ab�'` ✓，
                //   不是逐字节吐两个 ✗）。
                // `surrogateescape` 例外：**跨度内逐字节**映射 U+DC00+byte ✓
                //（`b'\xe2\x82('` ⇒ `'\udce2\udc82('` ✓）。
                let span = error_len.unwrap_or(value.len() - position);
                match errors {
                    "strict" | "surrogatepass" => {
                        return Err(utf8_decode_error(instance, value, position, error_len))
                    }
                    "ignore" => position += span,
                    "replace" => {
                        crate::wtf8::encode_code_point(0xFFFD, &mut out)
                            .expect("U+FFFD 可编码");
                        position += span;
                    }
                    "surrogateescape" => {
                        for byte in &value[position..position + span] {
                            crate::wtf8::encode_code_point(0xDC00 + u32::from(*byte), &mut out)
                                .expect("U+DC80..U+DCFF 在 WTF-8 范围内");
                        }
                        position += span;
                    }
                    other => return Err(builtin_error_handler_failure(instance, "utf-8", other)),
                }
            }
        }
    }
    Ok((out, value.len()))
}

/// **`ascii` 解码**（`surrogateescape`：非法单字节 ⇒ `U+DC00+byte`；`surrogatepass` 等同 strict ✓）。
pub(crate) fn decode_ascii_builtin(
    instance: &Instance,
    value: &[u8],
    errors: &str,
) -> Result<Vec<u8>, ExecError> {
    let mut out: Vec<u8> = Vec::with_capacity(value.len());
    for (position, byte) in value.iter().enumerate() {
        if *byte < 0x80 {
            out.push(*byte);
            continue;
        }
        match errors {
            "ignore" => {}
            "replace" => {
                crate::wtf8::encode_code_point(0xFFFD, &mut out).expect("U+FFFD 可编码");
            }
            "surrogateescape" => {
                crate::wtf8::encode_code_point(0xDC00 + u32::from(*byte), &mut out)
                    .expect("U+DC80..U+DCFF 在 WTF-8 范围内");
            }
            "strict" | "surrogatepass" => {
                return Err(instance.raise_builtin_error(
                    "UnicodeDecodeError",
                    &format!(
                        "'ascii' codec can't decode byte 0x{byte:02x} in position {position}: ordinal not in range(128)"
                    ),
                ))
            }
            other => return Err(builtin_error_handler_failure(instance, "ascii", other)),
        }
    }
    Ok(out)
}

/// **`latin-1` 解码**（不可能失败）。
pub(crate) fn decode_latin1_builtin(value: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(value.len());
    for byte in value {
        crate::wtf8::encode_code_point(u32::from(*byte), &mut out).expect("latin-1 码点可编码");
    }
    out
}

/// **`cp437` 解码**（不可能失败）。
pub(crate) fn decode_cp437_builtin(value: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(value.len());
    for byte in value {
        let character = crate::instance::CP437[*byte as usize];
        crate::wtf8::encode_code_point(character as u32, &mut out)
            .expect("cp437 码点可编码");
    }
    out
}

/// **内置四档的解码快路径**（P3-38 S3a：返回 **WTF-8 字节**）。
pub(crate) fn decode_builtin(
    instance: &Instance,
    value: &[u8],
    codec: &'static str,
    errors: &str,
) -> Result<Vec<u8>, ExecError> {
    match codec {
        "utf-8" => decode_utf8_builtin(instance, value, errors, true).map(|(bytes, _)| bytes),
        "ascii" => decode_ascii_builtin(instance, value, errors),
        "latin-1" => Ok(decode_latin1_builtin(value)),
        "cp437" => Ok(decode_cp437_builtin(value)),
        _ => unreachable!("builtin_encoding 只回四档"),
    }
}

impl Instance {
    /// 调 `_codecs.lookup(encoding)`（**一处委派**：内置四档之外的名字全走它 ✓）。
    ///
    /// `_codecs.lookup` 自己会（①）查内建表、（②）问已注册的 search function、（③）**懒导入**
    /// `encodings` 再问 —— 因此这里不需要知道任何编码清单 ✓（白名单只有 [`builtin_encoding`] 一张）。
    pub(crate) fn  codec_registry_lookup(&self, encoding: &str) -> Result<NonNull<Header>, ExecError> {
        let unavailable = || {
            self.raise_builtin_error("LookupError", &format!("unknown encoding: {encoding}"))
        };
        let Some(modules) = self.modules() else {
            return Err(unavailable());
        };
        let Some(module) = self.dict_get(modules, "_codecs") else {
            return Err(unavailable());
        };
        let Some(namespace) = crate::executor::protocol::mounted_instance_dict(self, module) else {
            return Err(unavailable());
        };
        let Some(lookup) = self.dict_get(namespace, "lookup") else {
            return Err(unavailable());
        };
        let name = self.new_str(encoding);
        let result = crate::executor::call::call_value(self, lookup, &[name], &[]);
        // SAFETY: `name` 是本函数刚拿到的**新引用** ✓。
        unsafe { self.release_object(name.as_ptr()) };
        result
    }

    /// 编码器返回值归一：注册表里的编解码器照参照交 `(bytes, 消耗数)` 二元组；本层的内建四档
    /// `CodecInfo` 交裸 `bytes` ⇒ 两种形态都认 ✓（返回**新引用**）。
    pub(crate) fn  codec_output_value(&self, output: NonNull<Header>) -> Result<NonNull<Header>, ExecError> {
        let Some(items) = self.tuple_items(output) else {
            return Ok(output);
        };
        let Some(first) = items.first().copied() else {
            return Ok(output);
        };
        let retained = self.retain(first);
        // SAFETY: `output` 是调用方交来的**新引用** ⇒ 取完第一项就还掉 ✓。
        unsafe { self.release_object(output.as_ptr()) };
        Ok(retained)
    }

    /// 这个 `CodecInfo` 是不是**文本编码器**（`_is_text_encoding`；缺省 `True` ✓）。
    ///
    /// `rot13`／`base64` 一类是"任意对象编解码器"，`str.encode`／`bytes.decode` 碰到它们照参照报
    /// `LookupError: 'x' is not a text encoding; use codecs.encode() to handle arbitrary codecs` ✓
    /// （**不是** `TypeError`，实测 ✓；名字用**调用方给的原文**，`'ROT13'` 就报 `'ROT13'` ✓）。
    pub(crate) fn  codec_is_text_encoding(&self, info: NonNull<Header>) -> Result<bool, ExecError> {
        let Some(flag) = self.attribute_optional_of(info, "_is_text_encoding")? else {
            return Ok(true);
        };
        self.truthiness_of(flag)
    }

    /// **委派编码**：`_codecs.lookup(encoding).encode(text, errors)`（返回 bytes）。
    pub(crate) fn  delegate_encode(
        &self,
        text: &[u8],
        encoding: &str,
        errors: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        let info = self.codec_registry_lookup(encoding)?;
        if !self.codec_is_text_encoding(info)? {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!(
                    "'{encoding}' is not a text encoding; use codecs.encode() to handle arbitrary codecs"
                ),
            ));
        }
        let Some(method) = self.attribute_optional_of(info, "encode")? else {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!("unknown encoding: {encoding}"),
            ));
        };
        let text_value = self
            .new_str_wtf8(text)
            .expect("`str.encode` 的载荷必须是合法 WTF-8");
        let errors_value = self.new_str(errors);
        let result = crate::executor::call::call_value(self, method, &[text_value, errors_value], &[]);
        // SAFETY: 两个实参是本函数的**新引用**（`call_value` 自己也 retain 过一份）⇒ 用完归还 ✓。
        unsafe {
            self.release_object(text_value.as_ptr());
            self.release_object(errors_value.as_ptr());
        }
        self.codec_output_value(result?)
    }

    /// **委派解码**：`_codecs.lookup(encoding).decode(bytes, errors)`（返回 str）。
    pub(crate) fn  delegate_decode(
        &self,
        value: &[u8],
        encoding: &str,
        errors: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        let info = self.codec_registry_lookup(encoding)?;
        if !self.codec_is_text_encoding(info)? {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!(
                    "'{encoding}' is not a text encoding; use codecs.decode() to handle arbitrary codecs"
                ),
            ));
        }
        let Some(method) = self.attribute_optional_of(info, "decode")? else {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!("unknown encoding: {encoding}"),
            ));
        };
        let bytes_value = self.new_bytes(value);
        let errors_value = self.new_str(errors);
        let result = crate::executor::call::call_value(self, method, &[bytes_value, errors_value], &[]);
        // SAFETY: 同上 —— 两个实参是本函数的新引用 ✓。
        unsafe {
            self.release_object(bytes_value.as_ptr());
            self.release_object(errors_value.as_ptr());
        }
        self.codec_output_value(result?)
    }

    /// **按名字解字节** ✓（`bytes.decode`／`str(bytes, …)`／`_io` 的**一处真相** ✓）：
    /// 内置四档走快路径，其余**委派 `_codecs.lookup` 注册表**（⇒ `Lib/encodings/*` 全族可用 ✓）。
    pub fn decode_with_encoding(
        &self,
        value: &[u8],
        encoding: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        self.decode_with_encoding_and_errors(value, encoding, "strict")
    }

    /// [`Self::decode_with_encoding`] ＋ `errors`（P3-38 S3a：返回 **WTF-8 表示**的 `str` ✓）。
    pub fn decode_with_encoding_and_errors(
        &self,
        value: &[u8],
        encoding: &str,
        errors: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        if let Some(codec) = builtin_encoding(encoding) {
            let bytes = decode_builtin(self, value, codec, errors)?;
            return Ok(bytes_as_str(self, &bytes));
        }
        self.delegate_decode(value, encoding, errors)
    }

    /// **按名字编文本** ✓（`str.encode`／`_io` 的**一处真相** ✓）：内置四档走快路径，
    /// 其余委派 `_codecs.lookup` 注册表（返回 **bytes** ✓）。
    ///
    /// **P3-38 S3a**：这是**合法 UTF-8 输入**的便利入口（`_io` 用）；含代理的输入走
    /// [`Self::encode_wtf8_with_encoding_and_errors`] ✓。
    pub fn encode_with_encoding(
        &self,
        text: &str,
        encoding: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        self.encode_wtf8_with_encoding_and_errors(text.as_bytes(), encoding, "strict")
    }

    /// [`Self::encode_with_encoding`] ＋ `errors`（合法 UTF-8 输入便利入口）。
    pub fn encode_with_encoding_and_errors(
        &self,
        text: &str,
        encoding: &str,
        errors: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        self.encode_wtf8_with_encoding_and_errors(text.as_bytes(), encoding, errors)
    }

    /// **按名字编码 WTF-8 字节**（P3-38 S3a；`str.encode` 走这条 ⇒ 输入可含孤立代理 ✓）。
    pub fn encode_wtf8_with_encoding_and_errors(
        &self,
        text: &[u8],
        encoding: &str,
        errors: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        if let Some(codec) = builtin_encoding(encoding) {
            let bytes = encode_builtin(self, text, codec, errors)?;
            return Ok(self.new_bytes(&bytes));
        }
        self.delegate_encode(text, encoding, errors)
    }

    /// **内置四档的字节级解码**（P3-38 S3a；给 `_codecs` 模块用）：返回 **WTF-8 字节** ✓。
    pub fn decode_with_builtin_codec(
        &self,
        value: &[u8],
        codec: &str,
        errors: &str,
    ) -> Result<Vec<u8>, ExecError> {
        let Some(codec) = builtin_encoding(codec) else {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!("unknown encoding: {codec}"),
            ));
        };
        decode_builtin(self, value, codec, errors)
    }

    /// **内置四档的字节级编码**（P3-38 S3a；给 `_codecs` 模块用；输入是 **WTF-8 字节**）✓。
    pub fn encode_with_builtin_codec(
        &self,
        text: &[u8],
        codec: &str,
        errors: &str,
    ) -> Result<Vec<u8>, ExecError> {
        let Some(codec) = builtin_encoding(codec) else {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!("unknown encoding: {codec}"),
            ));
        };
        encode_builtin(self, text, codec, errors)
    }

    /// **UTF-8 单档增量解码**（P3-38 S3a；`_codecs.utf_8_decode` 用）：
    /// 返回 `(WTF-8 字节, 消耗字节数)` ✓；`final_round=false` 时末尾截断序列**留着** ✓。
    pub fn decode_utf8_with_errors(
        &self,
        value: &[u8],
        errors: &str,
        final_round: bool,
    ) -> Result<(Vec<u8>, usize), ExecError> {
        decode_utf8_builtin(self, value, errors, final_round)
    }
}
