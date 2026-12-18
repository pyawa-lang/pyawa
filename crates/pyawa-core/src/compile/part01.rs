// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// 编译模式（`BC-14`：**显式入参**，禁止从全局或环境推断）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 纯 Python 模式（`IM-1`）。
    PurePython,
    /// 扩展模式（`IM-1`）。
    Extension,
}

/// **`TS-31`**：检查档位——**编译期参数**（与模式、优化级同层）。
///
/// `TS-31` 已裁定的口径：输入通道是**编译期参数**（深层检查 ＝ 对容器元素的**递归检查**，
/// 是**代码生成差异**而非运行期开关）；档位**必须**是可编码的有限集合，**至少**含
/// **浅层（默认）**与**深层**两种，具体编码由实现自选（本层：`0` ＝ 浅层、`1` ＝ 深层）。
///
/// 因为它是编译输入，产物**必须**带上它（`IM-19` 的头部、`IM-20` 的陈旧判定、
/// `IM-21` 的决定要素）——见 `pyawa-runtime` 的 `pyac`。
///
/// **两档的差别是"标签里带不带内层"**（`TS-31`："深层检查 ＝ 对容器元素的递归检查"，
/// 是**代码生成差异**）：
///
/// - **浅层（默认）**：只发**裸**类型标签（`int`／`list`）⇒ 执行器只判外类型（`TS-13`）
/// - **深层**：容器标签带内层（`(list, int)`）⇒ 执行器**递归**比元素（`TS-31`）
///
/// ⚠ **现状**：档位已是显式编译输入、也进产物（`IM-19`／`IM-20`／`IM-21`），但**编译器还没有
/// 标注支持** ⇒ 目前两者的代码段相同（差别只体现在头部字节）；"按标注发检查指令"（`BC-25`）
/// 随后接。执行器那半（带内层的标签就递归）**已落地**，见 `tests/boundary.rs`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckTier {
    /// 浅层（默认）：边界处只做类型标签检查（`TS-13`）。
    Shallow,
    /// 深层：对容器元素**递归检查**（`TS-31` 的可选档位）。
    Deep,
}

impl CheckTier {
    /// 头部里那一字节的编码（实现自选；`IM-19` 只固定**字段顺序**）。
    pub const fn as_byte(self) -> u8 {
        match self {
            CheckTier::Shallow => 0,
            CheckTier::Deep => 1,
        }
    }

    /// 从头部字节解回档位；未知取值给 `None`（调用方按"读不出来"处理）。
    pub const fn from_byte(byte: u8) -> Option<CheckTier> {
        match byte {
            0 => Some(CheckTier::Shallow),
            1 => Some(CheckTier::Deep),
            _ => None,
        }
    }
}

/// 常量表里的一项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Constant {
    /// `None`。
    None,
    /// **`...`**（第 177 轮，`P1-10` 的表达式面）：常量池里就是那个单例 ✓。
    Ellipsis,
    /// `True`／`False`（实测：走 `LOAD_CONST`，常量表里就是它们）。
    Bool(bool),
    /// 整数。
    Int(i64),
    /// **任意精度整数**（第 285 轮）：**十进制**串 ✓（`P1-11` 的字面量面 ✓；
    /// 小整数仍走 `Int(i64)` ⇒ 小整数单例与既有夹具形状都不动 ✓）。
    BigInt(String),
    /// **浮点**（第 127 轮）：存 **IEEE-754 位模式**（`f64` 没有 `Eq`，本枚举派生 `Eq` ✓）。
    Float(u64),
    /// **复数常量**（task-29 ✓）：实部／虚部各存 **IEEE-754 位模式**（`f64` 没有 `Eq`，
    /// 本枚举派生 `Eq` ✓；`1j` 是 `real_bits = 0.0`、`imag_bits = 1.0` 的位模式 ✓）。
    Complex {
        real_bits: u64,
        imag_bits: u64,
    },
    /// 字符串（**合法 UTF-8**；字面量/common case 都是它 ✓）。
    Str(String),
    /// **含孤立代理的字符串常量**（P3-38 S2b ✓）：**已校验的 WTF-8 字节**。
    /// 合法 UTF-8 的字面量仍走 [`Constant::Str`]（常量池形状/夹具零变化 ✓）。
    StrWtf8(Vec<u8>),
    /// **`bytes` 字面量**（`P1-12`；不进 `co_consts` 的文本形态，实例化时建 `BytesObject`）。
    Bytes(Vec<u8>),
    /// **常量切片**（实测：界全是常量时参照把 `slice(...)` 放进常量池 ⇒ `LOAD_CONST slice(1, 2, None)`）。
    Slice {
        start: Option<i64>,
        stop: Option<i64>,
        step: Option<i64>,
    },
    /// **注解表达式**（第 287 轮）：`名字[实参…]` —— 注解**不进常量池** ✓，只是编译期的形状 ✓；
    /// `__annotate__` 单元按参照发 `LOAD_GLOBAL 名字; …; [BUILD_TUPLE n;] BINARY_OP 26` ✓
    /// （`dis` 逐条实测：`dict[str, object]` 带 `BUILD_TUPLE 2` ✓、`list[int]` 不带 ✓）。
    AnnSubscript {
        base: Box<Constant>,
        arguments: Vec<Constant>,
    },
    /// **注解里的 `|`**（PEP 604）：`int | None` ⇒ 两边各发一次再 `BINARY_OP 7` ✓。
    AnnUnion {
        left: Box<Constant>,
        right: Box<Constant>,
    },
    /// **注解里的列表**（`Callable[[int, str], None]` 的头一个实参 ✓）：发 `BUILD_LIST n` ✓。
    AnnList(Vec<Constant>),
    /// **注解里的点号**（`types.FunctionType` 一类 ✓）：发 `LOAD_ATTR`（`dis` 实测 ✓）。
    AnnAttribute {
        base: Box<Constant>,
        name: String,
    },
    /// **注解里的字符串**（前向引用：`def f(a: "X")` ✓）：发 `LOAD_CONST`（**不是** `LOAD_GLOBAL` ✓）
    /// —— 与 `Any` 那种"名字标签"是两码事 ✓（那个走 `Constant::Str` 的旧口径 ✓）。
    AnnString(String),
    /// 嵌套的 code object（本层只有函数体那一种）。
    Code(Box<CompiledUnit>),
    /// **关键字名元组**（`CALL_KW` 之前那条 `LOAD_CONST`；实测紧邻它、名序照源码顺序）。
    Names(Vec<String>),
    /// **折叠出来的 `frozenset`**（实测：`{1, 2, 3}` 这类 **3 个以上**元素且全常量的集合字面量，
    /// 参照发 `BUILD_SET 0; LOAD_CONST frozenset({…}); SET_UPDATE 1`）。
    FrozenSet(Vec<Constant>),
    /// **类型对象**（按名字引用；`TS-31` 的边界检查标签用）。
    ///
    /// 编译器不认识运行期的类型对象，只能按名字指——实例化时由 `type_named` 解析；
    /// 解析不到就跳过这一条检查（`instantiate` 的注释里写明）。
    Type(String),
    /// **标签元组**（`TS-31`／`TS-30` 的复合标签：`list[int]` ⇒ `(list, int)`）。
    Tuple(Vec<Constant>),
}

/// 编译产物（**纯数据**）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledUnit {
    /// `co_name`。
    pub name: String,
    /// `BC-4` 的 `co_qualname`：作用域链上的名字（模块是 `<module>`，模块级 `def f` 是 `f`，
    /// 类体是 `C`、其方法 `C.m`，函数里的函数是 `f.<locals>.g`）。**实测**口径见测试。
    pub qualname: String,
    /// `co_argcount`。
    pub argcount: usize,
    /// `co_posonlyargcount`。
    pub posonlyargcount: usize,
    /// `co_kwonlyargcount`。
    pub kwonlyargcount: usize,
    /// `co_nlocals`。
    pub nlocals: usize,
    /// `co_flags`。
    pub flags: u32,
    /// **`co_firstlineno`**（round 176）：模块＝1，函数／类体＝`def`／`class` 那一行 ✓
    /// （参照口径；本层先前一律 1 ⇒ `test_frame.test_repr` 的 `offset` 全错 ✗）。
    /// `0` ＝ 未知（从 `.pyac` 旧格式读回时不会出现——格式版本已随字段一起升 ✓）。
    pub firstlineno: usize,
    /// `co_names`。
    pub names: Vec<String>,
    /// `co_varnames`。
    pub varnames: Vec<String>,
    /// `BC-45` 的 `co_cellvars`（类体的 `__classdict__` 就在这里）。
    pub cellvars: Vec<String>,
    /// `BC-45` 的 `co_freevars`。
    pub freevars: Vec<String>,
    /// **本作用域向外层"索取"的名字**（既不在自己的 `varnames`、也不在本层 cell 里）——
    /// 需求分析的载体：探针编译出的内层单元把它带上来，于是自由名能**逐层上浮** ✓，
    /// 两层闭包（`def a(): x=1; def b(): def c(): return x`）才成立（第 298 轮）。
    /// 纯本层分析用（只有 `analyze_cells` 读写它 ✓）。
    pub demanded: Vec<String>,
    /// `co_consts`。
    pub constants: Vec<Constant>,
    /// 字节码（每码元 2 字节：`opcode` ＋ `oparg`；带缓存的指令后跟等宽零填充）。
    pub code: Vec<u8>,
    /// **`BC-18` 的位置表**：与指令一一对应（起始行／结束行／起始列／结束列；行从 1 起、列从 0 起）。
    /// **`BC-4` 扩**：位置四元组的**每一项都可空**——参照给**合成指令**（`MAKE_CELL`、
     /// 清理块、`PUSH_EXC_INFO` …）的就是 `None`，**禁止**用哨兵数值代替（那是第二个真相）。
    pub positions: Vec<(Option<u32>, Option<u32>, Option<u32>, Option<u32>)>,
    /// **`BC-54` 的异常表**（`co_exceptiontable`）：每条 4 个 6-bit varint（**码元**偏移：
    /// 起点、长度、目标、`depth<<1|lasti`）——`try`／`except` 的派发靠它（`BC-60` ①）。
    pub exceptiontable: Vec<u8>,
}

/// 编译失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    /// 语法不认识（消息是本层自己的，**还没**对齐参照实现的 `SyntaxError` 文本）。
    Syntax(String),
    /// 认识但还没接线（消息说明是哪一件）。
    Unsupported(String),
    /// **编译期类型错**（`TS-47` 的静态那一半）：能静态判定的赋值不符。
    ///
    /// 与 [`CompileError::Syntax`]／[`CompileError::Unsupported`] 分开：这不是"语法不认识"、
    /// 也不是"还没接线"，而是**程序写错了类型**（消息含变量名／期望／实际／位置）。
    /// 导入时映射成 `TypeAssignmentError`（与运行期赋值检查同族，`TS-47`）。
    TypeAssignment(String),
    /// **编译期栈预算超限**（深嵌套源码；消息对齐参照的
    /// `MemoryError: Parser stack overflowed - Python source too complex to parse`）。
    ///
    /// 本层的 parser/emitter 是 Rust 递归 ⇒ 用**实际栈用量预算**守住（`PYAWA_PARSE_STACK`，
    /// 见 `Lexed::check_parse_stack`）；参照用堆上的 parser stack，超限同样报 `MemoryError`。
    Memory(String),
}

/// 源码里的一段跨度（行从 1 起、列从 0 起）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) line_start: u32,
    pub(crate) line_end: u32,
    pub(crate) col_start: u32,
    pub(crate) col_end: u32,
}

impl Span {
    pub(crate) const fn new(line_start: u32, line_end: u32, col_start: u32, col_end: u32) -> Span {
        Span { line_start, line_end, col_start, col_end }
    }

    pub(crate) const fn synthetic() -> Span {
        // 模块 `RESUME` 的位置（实测 `(0, 1, 0, 0)`）
        Span::new(0, 1, 0, 0)
    }

    /// 从 `self` 到 `other` 的整段（"整个表达式／整条语句"的位置）。
    pub(crate) fn  to(self, other: Span) -> Span {
        Span {
            line_start: self.line_start,
            line_end: other.line_end,
            col_start: self.col_start,
            col_end: other.col_end,
        }
    }
}

/// **`compile(source, filename, "single")` 的交互式编译**（round 51）：与 [`compile`] 同一条路，
/// 只是把**顶层表达式语句**包成一次显示钩子调用 —— 参照的交互模式会把每个表达式的值经
/// `sys.displayhook` 打出来 ✓（`doctest` 的每个示例表达式都靠它 ✓）。
///
/// 显示钩子用**内建名字** [`INTERACTIVE_DISPLAY_HOOK`]（stdlib 的 `builtins` 里登记，见
/// `crates/pyawa-stdlib`）—— 这样生成的模块级代码**不需要**先 `import sys` ✓。
pub const INTERACTIVE_DISPLAY_HOOK: &str = "__pyawa_displayhook__";

/// 见 [`INTERACTIVE_DISPLAY_HOOK`]；`mode`／`tier`／`optimization` 的契约同 [`compile`]。
pub fn compile_interactive(
    source: &str,
    filename: &str,
    mode: Mode,
    tier: CheckTier,
    optimization: u8,
) -> Result<CompiledUnit, CompileError> {
    let _ = optimization;
    let lexed = lex(source, mode)?;
    let mut statements = parse_module(&lexed)?;
    // **私有名改写**（`task-5`）：在**所有**下游（typecheck／符号分析／发射）之前做一次。
    // 交互式显示的包装用 `__pyawa_displayhook__`（dunder ⇒ 不受改写影响）。
    mangle::mangle_module(&mut statements);
    // **`nonlocal` 绑定的编译期校验**（task-12）：改写之后做 ⇒ 报错名是改写后的名字（参照同）。
    validate_nonlocal_bindings(&statements)?;
    wrap_interactive_expressions(&mut statements);
    if mode == Mode::Extension {
        typecheck::check(&statements, filename, &[])?;
    }
    let unit = compile_scope(
        "<module>",
        "<module>",
        &[],
        &[],
        None,
        None,
        None,
        mode,
        tier,
        &statements,
        ScopeKind::Module,
        false,
        false,
        &[],
        Span::synthetic(),
    )?;
    verify::check(&unit)?;
    Ok(unit)
}

/// **交互式显示**：把**模块级代码对象里**的表达式语句包成显示钩子调用 ✓（round 63）。
///
/// 参照的交互编译器把 `INTRINSIC_PRINT` 加在**模块层代码**的每条表达式语句上——**包括
/// `if`／`for`／`while`／`try`／`with` 的体**（`dis` 实测 ✓）；**不进** `def`／`class` 体
/// （那是独立代码对象，参照也不加 ✓）。先前只包**顶层**一条 ✗ ⇒ doctest 里 `try: …; True`
/// 这类例子显示不出值（`test_extcall` 的 `silence = id(1, *{}); True` ⇒ "Got nothing" ✓）。
pub(crate) fn wrap_interactive_expressions(statements: &mut [Statement]) {
    for statement in statements.iter_mut() {
        match statement {
            Statement::Expression(value, span) => {
                let display = Expression::Name(INTERACTIVE_DISPLAY_HOOK.to_owned(), *span);
                let original =
                    core::mem::replace(value, Expression::Constant(Constant::None, *span));
                let order = vec![PositionalArgument::Plain(original.clone())];
                *value = Expression::Call {
                    function: Box::new(display),
                    arguments: vec![original],
                    positional_order: order,
                    star_arguments: Vec::new(),
                    keywords: Vec::new(),
                    dict_arguments: Vec::new(),
                    callee_span: *span,
                    span: *span,
                };
            }
            // 递归进**同一代码对象**的复合语句体（`def`／`class` 体是独立代码对象 ⇒ 跳过 ✓）。
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                wrap_interactive_expressions(then_body);
                wrap_interactive_expressions(else_body);
            }
            Statement::For {
                body, else_body, ..
            }
            | Statement::While {
                body, else_body, ..
            } => {
                wrap_interactive_expressions(body);
                wrap_interactive_expressions(else_body);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                wrap_interactive_expressions(body);
                for handler in handlers.iter_mut() {
                    wrap_interactive_expressions(&mut handler.body);
                }
                wrap_interactive_expressions(else_body);
                wrap_interactive_expressions(finally_body);
            }
            Statement::With { body, .. } => {
                wrap_interactive_expressions(body);
            }
            Statement::Match { cases, .. } => {
                for case in cases.iter_mut() {
                    wrap_interactive_expressions(&mut case.body);
                }
            }
            _ => {}
        }
    }
}

/// 编译一段源码（`BC-16`：纯函数——同样的入参给同样的产物）。
///
/// `mode`（`BC-14`）、`tier`（`TS-31`）与 `optimization`（`IM-19`）都是**显式编译输入**，
/// **禁止**取默认值；它们与源码、指令集版本一起决定产物（`IM-21` 的五要素）。
///
/// `optimization` 的取值范围由**调用方**的契约给（ABI 侧见 `AB-61`）；本层**还没有优化器**，
/// 取值目前**不改变发射**——它作为输入在此**显式声明为暂不参与发射**（见下面的 `let _`），
/// 不是漏用。等 Pyawa 的 `-O` 语义有规格时，这一格就是落点。
pub fn compile(
    source: &str,
    filename: &str,
    mode: Mode,
    tier: CheckTier,
    optimization: u8,
) -> Result<CompiledUnit, CompileError> {
    // 无宿主函数声明（普通宿主／测试）⇒ 与既有行为逐字节一致（`AB-69` ③）。
    compile_with_host_functions(source, filename, mode, tier, optimization, &[])
}
/// 一条**编译期诊断**（`TS-41` 批量诊断；`pyawa check` 与 LSP 的数据源）。
///
/// 字段口径（PLAN §10.1 的 `--format=json`）：`file`／`line`（1 基）／`col`（1 基）／`code`／
/// `severity`／`message`。`code` 取值：`"syntax"`（词法／语法）／`"unsupported"`（尚未接线）／
/// `"type"`（`TS-47` 静态类型）。**只编译不执行**：本结构只由 [`check_source`] 产出。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// 源文件名（调用方给的 `filename`，不解析/不规范化）。
    pub file: String,
    /// 行号（**1 基**；提取不到时 0）。
    pub line: u32,
    /// 列号（**1 基**；提取不到时 0）。
    pub col: u32,
    /// 诊断类别：`"syntax"`／`"unsupported"`／`"type"`。
    pub code: String,
    /// 严重级：v1 全是 `"error"`（`TS-41` 只要求错误诊断；警告将来加值）。
    pub severity: String,
    /// 消息文本（与执行路径的编译错误同源 ✓）。
    pub message: String,
}

/// **只编译不执行**的诊断入口（`pyawa check`／LSP 的数据源）：返回**批量**诊断（不遇首错即止）。
///
/// 口径（PLAN §10.1）：
/// * `.py`（[`Mode::PurePython`]）**只出语法类**诊断（`TS-26`／`MS-19`：`.py` 的标注**不产生**
///   任何检查）；`.pyawa`（[`Mode::Extension`]）出语法 ＋ `TS-47` 类型诊断；
/// * 词法／语法错误最多一条（解析器本身不继续），**类型诊断批量收集**（`TS-41`）；
/// * 不改动任何既有编译行为：执行路径仍用 [`compile`]／[`compile_with_host_functions`]。
pub fn check_source(source: &str, filename: &str, mode: Mode) -> Vec<Diagnostic> {
    let lexed = match lex(source, mode) {
        Ok(lexed) => lexed,
        Err(error) => return vec![diagnostic_from_error(filename, &error)],
    };
    let statements = match parse_module(&lexed) {
        Ok(statements) => statements,
        Err(error) => return vec![diagnostic_from_error(filename, &error)],
    };
    let mut statements = statements;
    // **私有名改写**（`task-5`）：诊断与执行路径看到同一套名字。
    mangle::mangle_module(&mut statements);
    // **`nonlocal` 绑定的编译期校验**（task-12）：`check` 也报同一条 SyntaxError 诊断。
    if let Err(error) = validate_nonlocal_bindings(&statements) {
        return vec![diagnostic_from_error(filename, &error)];
    }
    if mode != Mode::Extension {
        // `.py`：**只语法**（`TS-26`／`MS-19`）——解析通过就 0 诊断。
        return Vec::new();
    }
    typecheck::check_diagnostics(&statements, filename, &[])
        .into_iter()
        .map(|diagnostic| Diagnostic {
            file: filename.to_owned(),
            line: diagnostic.line,
            col: diagnostic.col,
            code: "type".to_owned(),
            severity: "error".to_owned(),
            message: diagnostic.message,
        })
        .collect()
}

/// 把一条编译错误折成诊断（行／列从消息里的"第 L 行／列 C"标记提取；没有就 0）。
pub(crate) fn diagnostic_from_error(filename: &str, error: &CompileError) -> Diagnostic {
    let (code, message) = match error {
        CompileError::Syntax(message) => ("syntax", message.clone()),
        CompileError::Unsupported(message) => ("unsupported", message.clone()),
        CompileError::TypeAssignment(message) => ("type", message.clone()),
        CompileError::Memory(message) => ("memory", message.clone()),
    };
    let (line, col) = extract_message_location(&message);
    Diagnostic {
        file: filename.to_owned(),
        line,
        col,
        code: code.to_owned(),
        severity: "error".to_owned(),
        message,
    }
}

/// 从错误消息里提取位置：找中文标记 `第 <n> 行` 与 `列 <n>`（词法／语法错误的既有格式）。
///
/// 提取不到 ⇒ `(0, 0)`（`--format=json` 的字段仍在，`T-CX-8` 的"字段齐全"不受影响 ✓）。
pub(crate) fn extract_message_location(message: &str) -> (u32, u32) {
    pub(crate) fn  number_after(text: &str, marker: &str) -> Option<u32> {
        let start = text.find(marker)? + marker.len();
        let digits: String = text[start..]
            .chars()
            .skip_while(|character| *character == ' ')
            .take_while(|character| character.is_ascii_digit())
            .collect();
        digits.parse().ok()
    }
    let line = number_after(message, "第 ").unwrap_or(0);
    let col = number_after(message, "列 ").unwrap_or(0);
    (line, col)
}

/// **`AB-69`**：编译期调用点检查用的宿主函数声明（类型用**静态标签名**；`None` ＝ 平台类型／未知）。
///
/// 由 ABI 层从 `pa_type_expr` 签名投影出来（只投影**静态可判**的标签：int/bool/float/str/bytes/
/// list/dict 一族；宿主不透明类型与泛型参数投影成 `None` ⇒ 编译期放行、边界运行期兜底）。
#[derive(Debug, Clone, Default)]
pub struct HostFunctionSignature {
    /// 宿主函数在模块全局里的名字。
    pub name: String,
    /// 形参类型标签（与注册时的 `pa_sig.nparams` 一一对应）。
    pub parameters: Vec<Option<String>>,
    /// 返回类型标签（`None` ＝ 未声明／不可静态判定）。
    pub returns: Option<String>,
}

/// **`AB-69`**：带宿主函数声明表的编译入口（`TS-47` 的**调用点检查**用）。
///
/// 其它行为与 [`compile`] 完全一致；`host_functions` 只影响扩展模式（`Mode::Extension`）的
/// 静态检查，**不改发射**（`TS-5`：产物逐字节不变）。
pub fn compile_with_host_functions(
    source: &str,
    filename: &str,
    mode: Mode,
    tier: CheckTier,
    optimization: u8,
    host_functions: &[HostFunctionSignature],
) -> Result<CompiledUnit, CompileError> {
    // 口径与 [`compile`] 逐字相同；唯一区别是扩展模式的静态检查多一张宿主函数声明表。
    let _ = optimization;
    let lexed = lex(source, mode)?;
    let mut statements = parse_module(&lexed)?;
    // **私有名改写**（`task-5`）：一次性改写，下游全部看到改写过的一致名字。
    mangle::mangle_module(&mut statements);
    // **`nonlocal` 绑定的编译期校验**（task-12）：与参照同——编译期、在符号分析之前报错。
    validate_nonlocal_bindings(&statements)?;
    if mode == Mode::Extension {
        typecheck::check(&statements, filename, host_functions)?;
    }
    let unit = compile_scope(
        "<module>",
        "<module>",
        &[],
        &[],
        None,
        None,
        None,
        mode,
        tier,
        &statements,
        ScopeKind::Module,
        false,
        false,
        &[],
        Span::synthetic(),
    )?;
    verify::check(&unit)?;
    Ok(unit)
}



// **类体私有名改写**（`task-5`）：parse 之后、符号分析／typecheck／发射之前对 AST 做**一次**
// 文本改写（CPython 的 private name mangling）——见 `mangle` 模块头注释的实测口径。

/// **TS 注解表达式字符串 → [`crate::type_expr::TypeExpr`]**（`SPEC-type-system.md` §16 的
/// `TS-52`；M2 的公开入口）。
///
/// 纯语法层：**与实例无关**（不做名称解析/求值——那是 `TS-53` 的下一层）；语法错误/多余尾巴
/// 一律 `CompileError::Syntax`（宿主侧按 `AB-22` 映射成 `PA_ERR_INVALID`）。
pub fn parse_type_expression(
    text: &str,
) -> Result<crate::type_expr::TypeExpr, CompileError> {
    parser::parse_type_expression_text(text)
}

/// **标注覆盖率与严格档位**（`SPEC-type-system.md` §10 的 `TS-23`／`TS-24`／`TS-25`；M5）。
///
/// 纯编译期（`TS-24`）：词法→语法→遍历 AST，按 `TS-39` 分列统计（位置参数／仅关键字／
/// `*args`／`**kwargs`／返回／变量）＋模式（`IM-1`）＋档位（`TS-31`）。语法错 ⇒ `CompileError`
/// （与 `compile` 同一档；不跑类型检查、不发射，供宿主"不加载脚本先查覆盖率"）。
pub fn annotation_coverage(
    source: &str,
    _filename: &str,
    mode: Mode,
    tier: CheckTier,
) -> Result<coverage::AnnotationCoverage, CompileError> {
    let lexed = lex(source, mode)?;
    let statements = parse_module(&lexed)?;
    Ok(coverage::collect(&statements, mode, tier))
}



#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScopeKind {
    Module,
    Function,
    /// **类体**（`class C: …`）：作用域与函数不同——无参、无局部槽、flags 0；
    /// 序言要铺 `__module__`／`__qualname__`／`__firstlineno__`，收尾要铺 `__static_attributes__`。
    Class,
}


