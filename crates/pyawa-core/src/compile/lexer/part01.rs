use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Lexeme {
    Name(String),
    Int(i64),
    /// **装不进 `i64` 的整数字面量**（第 285 轮，`P1-11` 的剩余面）：存**十进制**串 ✓
    /// （常量池那一格也是十进制串 ✓ ⇒ 词法期只做一次进制换算 ✓）。
    BigInt(String),
    Str(String),
    /// **含孤立代理的字符串字面量**（P3-38 S2b ✓）：**已校验的 WTF-8 字节**。
    /// 合法 UTF-8 的字面量仍走 [`Lexeme::Str`]（旧路径/夹具零变化 ✓）。
    StrWtf8(Vec<u8>),
    /// **f-string 的原文**（`f'…'`／`rf'…'`；花括号留给 `parse_fstring` 切片）。
    /// `offset` 是**内容**在源码里的起始列（插值里的表达式要按它平移跨度）；
    /// `contents` 是**原文**（转义**不解码**——第 251 轮起由切段时按源下标解码 ⇒ 位点保留源偏移），
    /// `raw` 表示原始字符串（`r`／`rf` 前缀 ⇒ 反斜杠不解码）。
    FStr {
        contents: String,
        offset: u32,
        raw: bool,
    },
    /// **`bytes` 字面量**（`P1-12`／`b'…'`）：转义在**词法**这一层就解成字节。
    Bytes(Vec<u8>),
    /// **`$`**（round 85）：**只为 `_tokenize` 视图**保留的词素（`inspect.signature` 的文本签名
    /// 里 `$self`／`$type` 要被 `tokenize` 当成 `OP` ✓；CPython 的 C tokenizer 同口径 ✓）。
    /// 编译路径（`lex` 的解析器消费者）遇到它照样报语法错 ✓ —— 参照的**语法**也不接受 `$` ✓。
    Dollar,
    Assign,
    /// `+=` 一族（增强赋值）。
    AugAssign(AugOperator),
    /// `@`（矩阵乘；与 `@=` 分开）。
    At,
    Plus,
    /// `.`（属性访问）
    Dot,
    Colon,
    /// **浮点字面量**（第 127 轮）：值是 **IEEE-754 位模式** ✓
    Float(u64),
    /// **虚部字面量**（task-29 ✓）：`1j`／`1.5j`／`1e3j` —— 值＝**虚部**的 IEEE-754 位模式
    /// （实部恒为 `0.0`；`Constant::Complex` 在编译期补实部 ✓）。
    Imaginary(u64),
    /// `:=`（**海象**／赋值表达式；与 `:` 分开 ✓）
    Walrus,
    LeftParen,
    RightParen,
    Comma,
    /// **`;`**（简单语句分隔符，第 405 轮）：与 `Newline` **分开** ✓ —— 行内 `if` 的
    /// 分号语句表后面还能跟**次行的 `else:`** ✓；先前一律折成 `Newline` ✗ ⇒ 行内体在
    /// 第一个 `;` 处就"收尾" ✗ ⇒ 下一个分句被当成新语句、随后的 `else` 成孤儿 ✗。
    Semicolon,
    Newline,
    Indent,
    Dedent,
    Return,
    Def,
    /// `class`
    Class,
    /// `nonlocal`
    Nonlocal,
    /// `global`
    Global,
    /// `yield`
    Yield,
    /// `raise`
    Raise,
    If,
    Else,
    While,
    For,
    In,
    Star,
    DoubleStar,
    Arrow,
    LeftBracket,
    LeftBrace,
    RightBracket,
    RightBrace,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    EqualEqual,
    NotEqual,
    End,
    /// `/`（形参表里的仅位置分隔符；除法未接线）
    Slash,
    /// `-`（减号／负号；`->` 是单独的 `Arrow`）
    Minus,
    /// `//`（整除）
    DoubleSlash,
    /// `%`
    Percent,
    /// `&`
    Ampersand,
    /// `|`
    Pipe,
    /// `^`
    Caret,
    /// `~`
    Tilde,
    /// `<<`
    LeftShift,
    /// `>>`
    RightShift,
    /// **`?`**（`TS-46` 的可空后缀；**只在扩展模式**下才会产生 —— 纯 Python 模式仍在下面
    /// 的"不认识的字符"臂报 `Syntax` ⇒ `BC-15` 直接成立 ✓）。
    Question,
}

/// 词法结果：单元 ＋ 与它**一一对应**的跨度。
pub(crate) struct Lexed {
    pub(crate) lexemes: Vec<Lexeme>,
    pub(crate) spans: Vec<Span>,
    /// **编译模式**（`BC-14` 的显式入参，词法期就带进来）：决定扩展词素（`?`）认不认；
    /// 语法层要判"扩展语法"时直接读它（免得给整张 parser 加参数）。
    pub(crate) mode: Mode,
    /// **括号内的物理换行**（`BC-62` 的多语句 `lambda` body 用）：值是"换行发生在第几个词素
    /// **之前**"（即 `line_breaks` 里出现 `i` ⇒ 词素 `i-1` 与 `i` 之间有一个物理换行）。
    ///
    /// 为什么必须有它 ✗：括号内是**隐式续行**，参照（与本次词法器）**不发** `Newline` 词素
    /// （`(...)` 里的多行表达式不能当语句边界 ✗）。但 `BC-62` 的 `( 语句… 末表达式 )` 要
    /// **用换行分隔语句** ⇒ 只有把"哪儿有物理换行"记下来，`lambda` 体那一处才能区分
    /// "多行表达式"（`(a +\n b)`）与"多条语句"（`(x = 1\n x)`）。
    ///
    /// **只在括号深度 > 0 时记**（深度 0 的换行本来就是 `Newline` 词素 ✓）；纯 Python 模式
    /// 也照记，但只有扩展模式的 `lambda` 体读它 ⇒ `.py` 的解析与产物**逐字节不变**（`TS-5`）。
    pub(crate) line_breaks: Vec<usize>,
    /// **编译期栈预算**（parser/emitter 递归守卫；`PYAWA_PARSE_STACK`，默认 512 KiB）：
    /// `stack_base` 是 `lex` 入口处的栈地址近似值（本轮之前没有更早的编译帧持有点）。
    pub(crate) stack_base: usize,
    pub(crate) stack_budget: usize,
}

/// 当前栈地址的近似值（`&局部变量` 即可）——只用于**相对**比较，不要求精确。
pub(crate) fn stack_address() -> usize {
    let marker = 0u8;
    core::ptr::addr_of!(marker) as usize
}

/// 编译期栈预算（字节）：默认 512 KiB（小栈宿主也留余量）；`PYAWA_PARSE_STACK` 覆盖，
/// 夹到 [64 KiB, 256 MiB]。CLI／对拍 harness 声明 64 MiB（512 MiB／64 MiB 线程）。
pub(crate) fn parse_stack_budget() -> usize {
    // **profile 相关默认**：debug 的 parser 帧大得多（Windows debug 实测：Lib 模块的正常嵌套
    // 解析超过 512 KiB ⇒ 误报），故 debug 默认 4 MiB；release 帧小，默认 512 KiB（小栈宿主更安全）。
    // 两者都可用 `PYAWA_PARSE_STACK` 覆盖（CLI／对拍 harness 声明 64 MiB）。
    #[cfg(debug_assertions)]
    const DEFAULT: usize = 4 * 1024 * 1024;
    #[cfg(not(debug_assertions))]
    const DEFAULT: usize = 512 * 1024;
    std::env::var("PYAWA_PARSE_STACK")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .map(|value| value.clamp(64 * 1024, 256 * 1024 * 1024))
        .unwrap_or(DEFAULT)
}

impl Lexed {
    /// **编译期栈守卫**（parser 的递归下降入口调用）：已用栈超过预算 ⇒
    /// `CompileError::Memory`（参照同文案的 `MemoryError`，不再撞穿原生栈）。
    pub(crate) fn check_parse_stack(&self) -> Result<(), CompileError> {
        let here = stack_address();
        // **只算"比 lexer 基准更深"的部分**：`stack_base` 记在 `lex` 帧里，而 parser 是在
        // `lex` 返回后、从更浅的 `compile` 帧开始的（栈向下增长 ⇒ parser 初始地址比 base 高）。
        // 若把两者绝对差当用量，会把 **lexer 帧大小**误算成 parser 用量（Windows debug 的 lexer
        // 帧更大 ⇒ ABI 小脚本误报 MemoryError，PR CI 实测）。⇒ 用 `saturating_sub`，只有 parser
        // 递归深过 base 才开始计数。
        let used = self.stack_base.saturating_sub(here);
        if used > self.stack_budget {
            return Err(CompileError::Memory(
                "Parser stack overflowed - Python source too complex to parse".to_owned(),
            ));
        }
        Ok(())
    }
}

/// 解一个 `bytes` 字面量里的转义（`characters` 从**反斜杠**那一位开始）。
///
/// 回 `(字节, 吃掉几个字符)`。支持集＝参照实测里出现过的那批：`\n \t \r \\ \' \" \a \b \f \v`、
/// `\xNN`（**两位**十六进制）、`\ooo`（一至三位八进制）。其余如实报**未实现**——`\u`／`\U`／
/// `\N{}` 在 bytes 里的口径没实测过，不猜。
/// 解码**一处**字符串转义（`position` 指在反斜杠上）⇒ `(WTF-8 字节, 消费的字符数)`。
///
/// **P3-38 S2b**：结果按 **WTF-8** 累积 —— `\uXXXX`／`\UXXXXXXXX` 解出**孤立代理**时用
/// [`crate::wtf8::encode_code_point`] 写 3 字节形式（不再 `char::from_u32` 拒绝 ✓）；
/// 合法标量仍写 UTF-8（与旧口径**逐字节相同** ✓）。行继续返回空字节（消费掉反斜杠与换行）。
/// `\N{…}` 具名转义要 Unicode 名字表 ⇒ 如实报未实现；认不出的转义按 CPython 原样留下。
pub(crate) fn lex_string_escape(
    characters: &[char],
    position: usize,
    literal_start: usize,
    literal_end: usize,
) -> Result<(Vec<u8>, usize), CompileError> {
    // `\N{…}` 的错误位置按参照是**相对字面量内容起点**的下标 ✓（`position` 是源码绝对下标）。
    let relative = position.saturating_sub(literal_start);
    let Some(next) = characters.get(position + 1).copied() else {
        return Err(CompileError::Syntax("反斜杠后面没有字符".to_owned()));
    };
    let mut out: Vec<u8> = Vec::new();
    let consumed = match next {
        'n' => {
            out.push(b'\n');
            2
        }
        't' => {
            out.push(b'\t');
            2
        }
        'r' => {
            out.push(b'\r');
            2
        }
        '\\' => {
            out.push(b'\\');
            2
        }
        '\'' => {
            out.push(b'\'');
            2
        }
        '"' => {
            out.push(b'"');
            2
        }
        'a' => {
            out.push(0x07);
            2
        }
        'b' => {
            out.push(0x08);
            2
        }
        'f' => {
            out.push(0x0C);
            2
        }
        'v' => {
            out.push(0x0B);
            2
        }
        '\n' => 2,
        '\r' => {
            if characters.get(position + 2) == Some(&'\n') {
                3
            } else {
                2
            }
        }
        'x' => {
            let value = lex_hex_value(characters, position + 2, 2)?;
            push_escaped_code_point(&mut out, value)?;
            4
        }
        'u' => {
            let value = lex_hex_value(characters, position + 2, 4)?;
            push_escaped_code_point(&mut out, value)?;
            6
        }
        'U' => {
            let value = lex_hex_value(characters, position + 2, 8)?;
            push_escaped_code_point(&mut out, value)?;
            10
        }
        digit @ '0'..='7' => {
            let (value, consumed) = lex_octal_escape(characters, position + 1, digit)?;
            // 八进制 <= 0xFF ⇒ 一定是标量 ✓（与旧口径同：那个码点的 UTF-8 字节）
            push_escaped_code_point(&mut out, u32::from(value))?;
            1 + consumed
        }
        // **`\N{…}` 具名转义**（C2 冷门语义）：查 `crate::unicode_names`（1.56 MB 生成数据，
        // `tools/gen_unicode_names.py` 生成；大小写不敏感、含别名与 CJK 算法名字 ✓）。
        // 错误消息照参照 CPython 3.14.4：位置是**反斜杠相对字面量内容起点**的下标区间 ✓
        //（`"\N"` ⇒ 0-1、`"\N{}"` ⇒ 0-2、`"\N{BULLET"` ⇒ 0-8、`"\N{nope}"` ⇒ 0-7）。
        'N' => {
            let malformed = || CompileError::Syntax(format!(
                "(unicode error) 'unicodeescape' codec can't decode bytes in position {relative}-{}: malformed \\N character escape",
                relative + 1,
            ));
            // 下一个必须是 `{`；不是 ⇒ 只消费 `\N`（位置 0-1 ✓）。
            if characters.get(position + 2) != Some(&'{') {
                return Err(malformed());
            }
            // `\N{}` ⇒ 位置 0-2（消费到 `{` 为止 ✓）。
            if characters.get(position + 3) == Some(&'}') {
                return Err(CompileError::Syntax(format!(
                    "(unicode error) 'unicodeescape' codec can't decode bytes in position {relative}-{}: malformed \\N character escape",
                    relative + 2,
                )));
            }
            let name_start = position + 3;
            let mut cursor = name_start;
            while let Some(&character) = characters.get(cursor) {
                if character == '}' {
                    break;
                }
                cursor += 1;
            }
            if characters.get(cursor) != Some(&'}') {
                // 扫到字符流末尾都没遇到 `}` ⇒ 消费到末尾（如 `"\N{BULLET"` ⇒ 0-8 ✓）。
                return Err(CompileError::Syntax(format!(
                    "(unicode error) 'unicodeescape' codec can't decode bytes in position {relative}-{}: malformed \\N character escape",
                    literal_end
                        .saturating_sub(literal_start)
                        .saturating_sub(1),
                )));
            }
            let name: String = characters[name_start..cursor].iter().collect();
            let consumed = cursor - position + 1;
            match crate::unicode_names::lookup(&name) {
                Some(character) => {
                    push_escaped_code_point(&mut out, character as u32)?;
                    consumed
                }
                None => {
                    return Err(CompileError::Syntax(format!(
                        "(unicode error) 'unicodeescape' codec can't decode bytes in position {relative}-{}: unknown Unicode character name",
                        relative + consumed - 1,
                    )))
                }
            }
        }
        other => {
            out.push(b'\\');
            let mut buffer = [0u8; 4];
            out.extend_from_slice(other.encode_utf8(&mut buffer).as_bytes());
            2
        }
    };
    Ok((out, consumed))
}

/// 把转义解出的**码点**按 WTF-8 写进字节流（孤立代理 ⇒ 3 字节形式 ✓；超界 ⇒ 语法错 ✓）。
pub(crate) fn push_escaped_code_point(
    out: &mut Vec<u8>,
    value: u32,
) -> Result<(), CompileError> {
    crate::wtf8::encode_code_point(value, out).map_err(|_| {
        CompileError::Syntax(format!("invalid unicode escape \\U{value:08x}"))
    })
}

/// 字符串转义的十六进制段（`\x` 2 位、`\u` 4 位、`\U` 8 位）⇒ 一个**码点值**（不检查范围）。
pub(crate) fn lex_hex_value(
    characters: &[char],
    position: usize,
    digits: usize,
) -> Result<u32, CompileError> {
    let mut value: u32 = 0;
    for offset in 0..digits {
        let Some(character) = characters.get(position + offset) else {
            return Err(CompileError::Syntax("十六进制转义不完整".to_owned()));
        };
        let Some(digit) = character.to_digit(16) else {
            return Err(CompileError::Syntax(format!(
                "(value error) invalid \\x escape at position {position}"
            )));
        };
        value = value * 16 + digit;
    }
    Ok(value)
}

/// 字符串转义的八进制段（最多 3 位、`0o400` 以上越界）。
pub(crate) fn lex_octal_escape(
    characters: &[char],
    position: usize,
    first: char,
) -> Result<(char, usize), CompileError> {
    let mut value = first.to_digit(8).expect("首字符已判过");
    let mut consumed = 1;
    while consumed < 3 {
        match characters.get(position + consumed).and_then(|item| item.to_digit(8)) {
            Some(digit) => {
                value = value * 8 + digit;
                consumed += 1;
            }
            None => break,
        }
    }
    if value > 0xFF {
        return Err(CompileError::Syntax("octal escape out of range".to_owned()));
    }
    char::from_u32(value)
        .map(|character| (character, consumed))
        .ok_or_else(|| CompileError::Syntax("invalid octal escape".to_owned()))
}

pub(crate) fn lex_bytes_escape(characters: &[char], position: usize) -> Result<(u8, usize), CompileError> {
    let simple = |byte: u8| Ok((byte, 2));
    match characters.get(1) {
        Some('n') => simple(b'\n'),
        Some('t') => simple(b'\t'),
        Some('r') => simple(b'\r'),
        Some('\\') => simple(b'\\'),
        Some('\'') => simple(b'\''),
        Some('"') => simple(b'"'),
        Some('a') => simple(0x07),
        Some('b') => simple(0x08),
        Some('f') => simple(0x0c),
        Some('v') => simple(0x0b),
        Some('x') => {
            let digits: String = characters
                .iter()
                .skip(2)
                .take(2)
                .take_while(|character| character.is_ascii_hexdigit())
                .collect();
            if digits.len() != 2 {
                // 实测：`b'\x1'` ⇒ `(value error) invalid \x escape at position 0`
                // （位置是反斜杠相对**字面量内容**起点的下标；`b'a\x1'` ⇒ 1）
                return Err(CompileError::Syntax(format!(
                    "(value error) invalid \\x escape at position {position}"
                )));
            }
            let byte = u8::from_str_radix(&digits, 16)
                .map_err(|_| CompileError::Syntax("invalid \\x escape".to_owned()))?;
            Ok((byte, 4))
        }
        Some(first) if first.is_digit(8) => {
            let digits: String = characters
                .iter()
                .skip(1)
                .take(3)
                .take_while(|character| character.is_digit(8))
                .collect();
            let code = u32::from_str_radix(&digits, 8)
                .map_err(|_| CompileError::Syntax("invalid octal escape".to_owned()))?;
            if code > 0xFF {
                return Err(CompileError::Syntax("octal escape out of range".to_owned()));
            }
            Ok((code as u8, 1 + digits.chars().count()))
        }
        // **bytes 里的 `\N`**：参照 3.14.4 把它**原样留下**（`b"\\N{BULLET}"` ⇒ `b'\\\\N{BULLET}'`，
        // 只给一条 `SyntaxWarning: "\N" is an invalid escape sequence`）；本层不出 warning，如实记 ✓。
        Some('N') => Ok((b'\\', 1)),
        Some(other) => Err(CompileError::Unsupported(format!(
            "bytes 字面量里的转义 \\{other} 尚未接线"
        ))),
        None => Err(CompileError::Syntax(
            "unterminated string literal (detected at line 1)".to_owned(),
        )),
    }
}

/// **标识符继续字符**（PEP 3131 的 XID_Continue 近似，task-45 ✓）：字母数字／下划线之外，
/// 还包括**组合记号**与**变体选择符**那批（官方 `test_unicode_identifiers.py:10` 的
/// `x` 后跟 U+E0100 正是变体选择符 —— Rust 的 `char::is_alphanumeric` 不含它 ✗ ⇒ 先前
/// 在词法期报"不认识的字符" ✓）。这里按**常用区间**收：覆盖组合用记号（Mn/Mc/Me 的主要块）
/// 与变体选择符；XID_Start 仍用 `is_alphabetic`（字母面足够）。
pub(crate) fn is_identifier_continue(character: char) -> bool {
    if character == '_' || character.is_alphanumeric() {
        return true;
    }
    matches!(
        character as u32,
        0x0300..=0x036F      // Combining Diacritical Marks
            | 0x0483..=0x0489 // Cyrillic combining
            | 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7
            | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670
            | 0x06D6..=0x06DC | 0x06DF..=0x06E4 | 0x06E7..=0x06E8 | 0x06EA..=0x06ED
            | 0x0900..=0x0903 | 0x093A..=0x093C | 0x093E..=0x094F | 0x0951..=0x0957
            | 0x0962..=0x0963 | 0x0981..=0x0983 | 0x09BC | 0x09BE..=0x09CD
            | 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF // Combining Diacritical Marks Extended
            | 0x1DC0..=0x1DFF // Combining Diacritical Marks Supplement
            | 0x20D0..=0x20F0 // Combining Diacritical Marks for Symbols
            | 0x302A..=0x302F | 0x3099..=0x309A
            | 0xFE00..=0xFE0F // Variation Selectors
            | 0xFE20..=0xFE2F // Combining Half Marks
            | 0xE0100..=0xE01EF // Variation Selectors Supplement
    )
}

pub(crate) fn normalized_source(source: &str) -> std::borrow::Cow<'_, str> {
    if source.contains('\r') {
        std::borrow::Cow::Owned(source.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(source)
    }
}


