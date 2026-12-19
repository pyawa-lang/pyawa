// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `Dialect(源对象?, **fmtparams)`（等价参照 `_call_dialect`）：**新引用**的 `Dialect` 实例。
pub(crate) fn build_dialect(
    instance: &Instance,
    source: Option<NonNull<Header>>,
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let ty = dialect_type(instance);
    let type_value = instance.type_value(ty);
    let positional: Vec<NonNull<Header>> = source.into_iter().collect();
    let outcome = pyawa_core::call_value(instance, type_value, &positional, kwargs);
    instance.release(type_value);
    outcome
}

// ---- `_csv.reader` ------------------------------------------------------------------

pub(crate) fn reader_type(instance: &Instance) -> NonNull<pyawa_core::TypeObject> {
    if let Some(existing) = instance.type_named("_csv.reader") {
        return existing;
    }
    let ty = instance.new_attribute_type("_csv.reader");
    for (name, handler) in [
        ("__init__", disallow_instantiation_native as NativeFn),
        ("__iter__", reader_iter_native as NativeFn),
        ("__next__", reader_next_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.set_type_attribute(ty, name, function);
    }
    for (name, getter) in [
        ("dialect", reader_dialect_getter as NativeFn),
        ("line_num", reader_line_num_getter as NativeFn),
    ] {
        if let Some(property) = readonly_property(instance, getter) {
            instance.set_type_attribute(ty, name, property);
        }
    }
    ty
}

/// `_csv.Reader()`／`_csv.Writer()`：照参照 `DISALLOW_INSTANTIATION` 报 `TypeError`。
pub(crate) fn disallow_instantiation_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Err(type_error(
        instance,
        "cannot create '_csv.reader' instances".to_owned(),
    ))
}

pub(crate) fn reader_dialect_getter(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("AttributeError", "dialect"));
    };
    load_required(instance, this, R_DIALECT)
}

pub(crate) fn reader_line_num_getter(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("AttributeError", "line_num"));
    };
    load_required(instance, this, R_LINE_NUM)
}

/// 分配一个挂着私有状态的实例。
pub(crate) fn make_instance(
    instance: &Instance,
    ty: NonNull<pyawa_core::TypeObject>,
) -> NonNull<Header> {
    instance
        .alloc(AttributeObject::new(ty, RefCell::new(None)))
        .into_raw()
        .cast::<Header>()
}

/// `_csv.reader(iterable, dialect='excel', **fmtparams)`。
pub(crate) fn reader_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.is_empty() {
        return Err(type_error(
            instance,
            "reader expected at least 1 argument, got 0".to_owned(),
        ));
    }
    if args.len() > 2 {
        return Err(type_error(
            instance,
            format!(
                "reader expected at most 2 arguments, got {}",
                args.len()
            ),
        ));
    }
    let iterator = instance.iter_object(args[0])?;
    let dialect = match build_dialect(instance, args.get(1).copied(), kwargs) {
        Ok(dialect) => dialect,
        Err(error) => {
            instance.release(iterator);
            return Err(error);
        }
    };
    let reader = make_instance(instance, reader_type(instance));
    store(instance, reader, R_INPUT, iterator);
    store(instance, reader, R_DIALECT, dialect);
    store(instance, reader, R_LINE_NUM, instance.new_int(0));
    Ok(reader)
}

/// `reader.__iter__()`：返回自身 ✓。
pub(crate) fn reader_iter_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = this_of(bound, args) else {
        return Err(type_error(instance, "__iter__() 缺少 self".to_owned()));
    };
    Ok(instance.retain(this))
}

// 解析状态（照 `_csv.c` 的 `ParserState`）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParserState {
    StartRecord,
    StartField,
    EscapedChar,
    InField,
    InQuotedField,
    EscapeInQuotedField,
    QuoteInQuotedField,
    EatCrnl,
    AfterEscapedCrnl,
}

/// 读侧的字段列表（**持有**一批新引用；出错时统一归还）。
pub(crate) struct FieldList<'a> {
    pub(crate) instance: &'a Instance,
    pub(crate) items: Vec<NonNull<Header>>,
}

impl<'a> FieldList<'a> {
    pub(crate) fn  new(instance: &'a Instance) -> Self {
        Self { instance, items: Vec::new() }
    }

    pub(crate) fn  push(&mut self, value: NonNull<Header>) {
        self.items.push(value);
    }

    pub(crate) fn  into_list(mut self) -> NonNull<Header> {
        let items = core::mem::take(&mut self.items);
        self.instance.new_list(items)
    }

    pub(crate) fn  take_from(&mut self) -> NonNull<Header> {
        let mut moved = Self { instance: self.instance, items: Vec::new() };
        core::mem::swap(&mut moved, self);
        moved.into_list()
    }
}

impl Drop for FieldList<'_> {
    fn drop(&mut self) {
        for value in self.items.drain(..) {
            self.instance.release(value);
        }
    }
}

/// 一次 `__next__` 的解析机器（状态在**本函数内**；参照也是 `parse_reset` 每次重来）。
pub(crate) struct Parser<'a, 'b> {
    pub(crate) instance: &'a Instance,
    pub(crate) spec: &'b DialectSpec,
    pub(crate) field_limit: i64,
    pub(crate) fields: FieldList<'a>,
    pub(crate) field: String,
    pub(crate) state: ParserState,
    pub(crate) unquoted: bool,
}

impl<'a, 'b> Parser<'a, 'b> {
    pub(crate) fn  add_char(&mut self, character: char) -> Result<(), ExecError> {
        if self.field.chars().count() as i64 >= self.field_limit {
            return Err(raise_csv_error(
                self.instance,
                &format!("field larger than field limit ({})", self.field_limit),
            ));
        }
        self.field.push(character);
        Ok(())
    }

    /// 照 `parse_save_field`：`QUOTE_NOTNULL`／`QUOTE_STRINGS` 的空**未加引号**字段是 `None`；
    /// `QUOTE_NONNUMERIC`／`QUOTE_STRINGS` 的非空未加引号字段转 `float`。
    pub(crate) fn  save_field(&mut self) -> Result<(), ExecError> {
        let quoting = self.spec.quoting;
        if self.unquoted
            && self.field.is_empty()
            && (quoting == QUOTE_NOTNULL || quoting == QUOTE_STRINGS)
        {
            self.fields.push(self.instance.new_none());
            return Ok(());
        }
        let text = core::mem::take(&mut self.field);
        if self.unquoted
            && !text.is_empty()
            && (quoting == QUOTE_NONNUMERIC || quoting == QUOTE_STRINGS)
        {
            let float_type = self
                .instance
                .type_named("float")
                .ok_or_else(|| self.instance.raise_builtin_error("RuntimeError", "float 未登记"))?;
            let text_value = self.instance.new_str(&text);
            let type_value = self.instance.type_value(float_type);
            let outcome =
                pyawa_core::call_value(self.instance, type_value, &[text_value], &[]);
            self.instance.release(type_value);
            self.instance.release(text_value);
            self.fields.push(outcome?);
        } else {
            self.fields.push(self.instance.new_str(&text));
        }
        Ok(())
    }

    /// 照 `parse_process_char`（逐分支转写；注释标出与 C 的分支对应）。
    pub(crate) fn  process_char(&mut self, character: Option<char>) -> Result<(), ExecError> {
        if self.state == ParserState::StartRecord {
            let Some(character) = character else {
                // 空行 - 返回 []
                return Ok(());
            };
            if character == '\n' || character == '\r' {
                self.state = ParserState::EatCrnl;
                return Ok(());
            }
            self.state = ParserState::StartField;
        }
        if self.state == ParserState::StartField {
            self.unquoted = true;
            let character = match character {
                None => {
                    self.save_field()?;
                    self.state = ParserState::StartRecord;
                    return Ok(());
                }
                Some(character) if character == '\n' || character == '\r' => {
                    self.save_field()?;
                    self.state = ParserState::EatCrnl;
                    return Ok(());
                }
                Some(character) => character,
            };
            if Some(character) == self.spec.quotechar && self.spec.quoting != QUOTE_NONE {
                self.unquoted = false;
                self.state = ParserState::InQuotedField;
            } else if Some(character) == self.spec.escapechar {
                self.state = ParserState::EscapedChar;
            } else if character == ' ' && self.spec.skipinitialspace {
                // 跳过字段前导空格
            } else if character == self.spec.delimiter {
                self.save_field()?;
            } else {
                self.add_char(character)?;
                self.state = ParserState::InField;
            }
            return Ok(());
        }
        match self.state {
            ParserState::EscapedChar => {
                if character == Some('\n') || character == Some('\r') {
                    self.add_char(character.expect("刚判过是 Some"))?;
                    self.state = ParserState::AfterEscapedCrnl;
                } else {
                    let value = character.unwrap_or('\n');
                    self.add_char(value)?;
                    self.state = ParserState::InField;
                }
            }
            ParserState::AfterEscapedCrnl => {
                if character.is_some() {
                    self.in_unquoted_field(character)?;
                }
            }
            ParserState::InField => self.in_unquoted_field(character)?,
            ParserState::InQuotedField => {
                let Some(character) = character else {
                    // 引号内的行尾 ⇒ 留给下一行
                    return Ok(());
                };
                if Some(character) == self.spec.escapechar {
                    self.state = ParserState::EscapeInQuotedField;
                } else if Some(character) == self.spec.quotechar && self.spec.quoting != QUOTE_NONE {
                    if self.spec.doublequote {
                        self.state = ParserState::QuoteInQuotedField;
                    } else {
                        self.state = ParserState::InField;
                    }
                } else {
                    self.add_char(character)?;
                }
            }
            ParserState::EscapeInQuotedField => {
                let value = character.unwrap_or('\n');
                self.add_char(value)?;
                self.state = ParserState::InQuotedField;
            }
            ParserState::QuoteInQuotedField => {
                let Some(character) = character else {
                    self.save_field()?;
                    self.state = ParserState::StartRecord;
                    return Ok(());
                };
                if self.spec.quoting != QUOTE_NONE && Some(character) == self.spec.quotechar {
                    // `""` ⇒ `"`（doublequote）
                    self.add_char(character)?;
                    self.state = ParserState::InQuotedField;
                } else if character == self.spec.delimiter {
                    self.save_field()?;
                    self.state = ParserState::StartField;
                } else if character == '\n' || character == '\r' {
                    self.save_field()?;
                    self.state = ParserState::EatCrnl;
                } else if !self.spec.strict {
                    self.add_char(character)?;
                    self.state = ParserState::InField;
                } else {
                    let quotechar = self.spec.quotechar.unwrap_or('"');
                    return Err(raise_csv_error(
                        self.instance,
                        &format!("'{}' expected after '{}'", self.spec.delimiter, quotechar),
                    ));
                }
            }
            ParserState::EatCrnl => {
                match character {
                    Some('\n') | Some('\r') => {
                        // 吃掉行尾
                    }
                    None => self.state = ParserState::StartRecord,
                    Some(_) => {
                        return Err(raise_csv_error(
                            self.instance,
                            "new-line character seen in unquoted field - do you need to open the file with newline=''?",
                        ));
                    }
                }
            }
            ParserState::StartRecord | ParserState::StartField => {
                unreachable!("START_RECORD／START_FIELD 已在上面处理")
            }
        }
        Ok(())
    }

    pub(crate) fn  in_unquoted_field(&mut self, character: Option<char>) -> Result<(), ExecError> {
        let Some(character) = character else {
            self.save_field()?;
            self.state = ParserState::StartRecord;
            return Ok(());
        };
        if character == '\n' || character == '\r' {
            self.save_field()?;
            self.state = ParserState::EatCrnl;
        } else if Some(character) == self.spec.escapechar {
            self.state = ParserState::EscapedChar;
        } else if character == self.spec.delimiter {
            self.save_field()?;
            self.state = ParserState::StartField;
        } else {
            self.add_char(character)?;
        }
        Ok(())
    }
}

/// `reader.__next__()`：照 `Reader_iternext` 逐行取、逐字符喂状态机。
pub(crate) fn reader_next_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = this_of(bound, args) else {
        return Err(type_error(instance, "__next__() 缺少 self".to_owned()));
    };
    let input = load_required(instance, this, R_INPUT)?;
    let dialect_object = load_required(instance, this, R_DIALECT)?;
    let limits = field_limit(instance);
    let mut line_num = match load(instance, this, R_LINE_NUM) {
        Some(value) => {
            let number = instance.int_value(value).unwrap_or(0);
            instance.release(value);
            number
        }
        None => 0,
    };
    let spec = match spec_from_object(instance, dialect_object) {
        Ok(spec) => spec,
        Err(error) => {
            instance.release(input);
            instance.release(dialect_object);
            return Err(error);
        }
    };
    instance.release(dialect_object);
    let mut parser = Parser {
        instance,
        spec: &spec,
        field_limit: limits,
        fields: FieldList::new(instance),
        field: String::new(),
        state: ParserState::StartRecord,
        unquoted: false,
    };
    let outcome = reader_next_core(instance, input, this, &mut parser, &mut line_num);
    instance.release(input);
    store(instance, this, R_LINE_NUM, instance.new_int(line_num));
    match outcome {
        Ok(Some(fields)) => Ok(fields),
        Ok(None) => Err(instance.raise_builtin_error("StopIteration", "")),
        Err(error) => Err(error),
    }
}

/// `__next__` 的主体：返回 `Some(row)` ＝ 一行；`None` ＝ 输入耗尽。
pub(crate) fn reader_next_core(
    instance: &Instance,
    input: NonNull<Header>,
    this: NonNull<Header>,
    parser: &mut Parser<'_, '_>,
    line_num: &mut i64,
) -> Result<Option<NonNull<Header>>, ExecError> {
    loop {
        match instance.advance_iterator(input)? {
            None => {
                if !parser.field.is_empty() || parser.state == ParserState::InQuotedField {
                    if parser.spec.strict {
                        return Err(raise_csv_error(instance, "unexpected end of data"));
                    }
                    parser.save_field()?;
                } else {
                    return Ok(None);
                }
                break;
            }
            Some(line) => {
                let Some(text) = instance.text_of(line).map(<str>::to_owned) else {
                    if instance.is_str_object(line) {
                        instance.release(line);
                        return Err(ExecError::Unsupported {
                            opcode: 0,
                            what: "_csv.reader：含孤立代理的 str 行未接线（P3-38 S3b）",
                        });
                    }
                    let name = type_display_name(instance, line);
                    instance.release(line);
                    return Err(raise_csv_error(
                        instance,
                        &format!(
                            "iterator should return strings, not {name} (the file should be opened in text mode)"
                        ),
                    ));
                };
                instance.release(line);
                *line_num += 1;
                store(instance, this, R_LINE_NUM, instance.new_int(*line_num));
                for character in text.chars() {
                    parser.process_char(Some(character))?;
                }
                parser.process_char(None)?;
            }
        }
        if parser.state == ParserState::StartRecord {
            break;
        }
    }
    Ok(Some(parser.fields.take_from()))
}

// ---- `_csv.writer` ------------------------------------------------------------------

pub(crate) fn writer_type(instance: &Instance) -> NonNull<pyawa_core::TypeObject> {
    if let Some(existing) = instance.type_named("_csv.writer") {
        return existing;
    }
    let ty = instance.new_attribute_type("_csv.writer");
    for (name, handler) in [
        ("__init__", writer_disallow_instantiation_native as NativeFn),
        ("writerow", writer_writerow_native as NativeFn),
        ("writerows", writer_writerows_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.set_type_attribute(ty, name, function);
    }
    if let Some(property) = readonly_property(instance, writer_dialect_getter as NativeFn) {
        instance.set_type_attribute(ty, "dialect", property);
    }
    ty
}

pub(crate) fn writer_disallow_instantiation_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Err(type_error(
        instance,
        "cannot create '_csv.writer' instances".to_owned(),
    ))
}

pub(crate) fn writer_dialect_getter(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("AttributeError", "dialect"));
    };
    load_required(instance, this, R_DIALECT)
}

/// `_csv.writer(fileobj, dialect='excel', **fmtparams)`。
pub(crate) fn writer_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.is_empty() {
        return Err(type_error(
            instance,
            "writer expected at least 1 argument, got 0".to_owned(),
        ));
    }
    if args.len() > 2 {
        return Err(type_error(
            instance,
            format!(
                "writer expected at most 2 arguments, got {}",
                args.len()
            ),
        ));
    }
    // 参照顺序：先取 `write` 方法（取不到 ⇒ TypeError），再建方言。
    let write = match instance.attribute_optional_of(args[0], "write") {
        Ok(Some(write)) => write,
        Ok(None) => {
            return Err(type_error(
                instance,
                "argument 1 must have a \"write\" method".to_owned(),
            ))
        }
        Err(error) => return Err(error),
    };
    if !instance.is_callable(write) {
        instance.release(write);
        return Err(type_error(
            instance,
            "argument 1 must have a \"write\" method".to_owned(),
        ));
    }
    let dialect = match build_dialect(instance, args.get(1).copied(), kwargs) {
        Ok(dialect) => dialect,
        Err(error) => {
            instance.release(write);
            return Err(error);
        }
    };
    let writer = make_instance(instance, writer_type(instance));
    store(instance, writer, W_WRITE, write);
    store(instance, writer, R_DIALECT, dialect);
    Ok(writer)
}

/// `PyNumber_Check` 的本层近似：`int`／`bool`／大整数／`float`／`complex`（数值类型）。
///
/// **如实偏差**：参照按 `tp_as_number->nb_*` 槽判（`Decimal` 一类也算数值）；本层按
/// 内建数值类型判 ⇒ 自定义数值类的 `QUOTE_NONNUMERIC` 判定可能不同（记在 §5.2.33）。
pub(crate) fn is_number(instance: &Instance, value: NonNull<Header>) -> bool {
    let ty = instance.type_of(value);
    if instance.int_of(value).is_some() {
        return true;
    }
    if instance.float_value(value).is_some() {
        return true;
    }
    ["complex"].iter().any(|name| {
        instance
            .type_named(name)
            .is_some_and(|base| instance.is_subtype(ty, base))
    })
}

/// 把一段字段文本转成本层可写的 `String`（`str` 直接取；`None` 给 `None`；其余 `str()`）。
pub(crate) fn field_text(
    instance: &Instance,
    value: NonNull<Header>,
) -> Result<Option<String>, ExecError> {
    if let Some(text) = instance.text_of(value) {
        return Ok(Some(text.to_owned()));
    }
    if value == instance.singletons().none() {
        return Ok(None);
    }
    let str_type = instance
        .type_named("str")
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "str 未登记"))?;
    let type_value = instance.type_value(str_type);
    let outcome = pyawa_core::call_value(instance, type_value, &[value], &[]);
    instance.release(type_value);
    let converted = outcome?;
    let text = instance
        .text_of(converted)
        .map(<str>::to_owned)
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "str() 没返回 str"))?;
    instance.release(converted);
    Ok(Some(text))
}

/// 写侧记录长度（只需知道“非空”与拼接，用 `String` 即可）。
pub(crate) fn join_append(
    instance: &Instance,
    spec: &DialectSpec,
    record: &mut String,
    num_fields: &mut usize,
    field: Option<&str>,
    mut quoted: bool,
) -> Result<(), ExecError> {
    let empty = field.map_or(true, <str>::is_empty);
    if empty && spec.delimiter == ' ' && spec.skipinitialspace {
        if spec.quoting == QUOTE_NONE
            || (field.is_none()
                && (spec.quoting == QUOTE_STRINGS || spec.quoting == QUOTE_NOTNULL))
        {
            return Err(raise_csv_error(
                instance,
                "empty field must be quoted if delimiter is a space and skipinitialspace is true",
            ));
        }
        quoted = true;
    }
    let mut data = String::new();
    if let Some(text) = field {
        for character in text.chars() {
            // 照 `join_append_data` 的**逐字符**判定（顺序与分支都一致 ✓）。
            let special = character == spec.delimiter
                || Some(character) == spec.escapechar
                || Some(character) == spec.quotechar
                || character == '\n'
                || character == '\r'
                || spec.lineterminator.contains(character);
            if special {
                let mut want_escape = false;
                if spec.quoting == QUOTE_NONE {
                    want_escape = true;
                } else {
                    if Some(character) == spec.quotechar {
                        if spec.doublequote {
                            // `""`（doublequote）：先加一个引号，再由公共追加写第二个。
                            data.push(character);
                        } else {
                            want_escape = true;
                        }
                    } else if Some(character) == spec.escapechar {
                        want_escape = true;
                    }
                    if !want_escape {
                        quoted = true;
                    }
                }
                if want_escape {
                    let Some(escapechar) = spec.escapechar else {
                        return Err(raise_csv_error(
                            instance,
                            "need to escape, but no escapechar set",
                        ));
                    };
                    data.push(escapechar);
                }
            }
            data.push(character);
        }
    }
    if *num_fields > 0 {
        record.push(spec.delimiter);
    }
    if quoted {
        if let Some(quotechar) = spec.quotechar {
            record.push(quotechar);
        }
    }
    record.push_str(&data);
    if quoted {
        if let Some(quotechar) = spec.quotechar {
            record.push(quotechar);
        }
    }
    *num_fields += 1;
    Ok(())
}

/// 写一行（核心）：`iter` 是**已取好的行迭代器**（由调用方持有并归还）。
pub(crate) fn write_row(
    instance: &Instance,
    writer: NonNull<Header>,
    iter: NonNull<Header>,
) -> Result<NonNull<Header>, ExecError> {
    let dialect_object = load_required(instance, writer, R_DIALECT)?;
    let spec = match spec_from_object(instance, dialect_object) {
        Ok(spec) => spec,
        Err(error) => {
            instance.release(dialect_object);
            return Err(error);
        }
    };
    instance.release(dialect_object);
    let write = load_required(instance, writer, W_WRITE)?;
    let mut guard = RefGuard::new(instance);
    guard.own(write);
    let mut record = String::new();
    let mut num_fields = 0usize;
    let mut null_field = false;
    loop {
        let Some(field) = instance.advance_iterator(iter)? else {
            break;
        };
        guard.own(field);
        let quoted = match spec.quoting {
            QUOTE_NONNUMERIC => !is_number(instance, field),
            QUOTE_ALL => true,
            QUOTE_STRINGS => instance.is_str_object(field),
            QUOTE_NOTNULL => field != instance.singletons().none(),
            _ => false,
        };
        null_field = field == instance.singletons().none();
        let text = field_text(instance, field)?;
        join_append(
            instance,
            &spec,
            &mut record,
            &mut num_fields,
            text.as_deref(),
            quoted,
        )?;
    }
    if num_fields > 0 && record.is_empty() {
        if spec.quoting == QUOTE_NONE
            || (null_field
                && (spec.quoting == QUOTE_STRINGS || spec.quoting == QUOTE_NOTNULL))
        {
            return Err(raise_csv_error(
                instance,
                "single empty field record must be quoted",
            ));
        }
        num_fields -= 1;
        join_append(instance, &spec, &mut record, &mut num_fields, None, true)?;
    }
    record.push_str(&spec.lineterminator);
    let line = instance.new_str(&record);
    let outcome = pyawa_core::call_value(instance, write, &[line], &[]);
    instance.release(line);
    outcome
}

