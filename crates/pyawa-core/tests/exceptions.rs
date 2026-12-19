// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 异常族的前半（**能抛**）：`BaseException` 层次、异常实例载荷、`RAISE_VARARGS`。
//!
//! 依据：`BC-60`（① `depth`／`lasti` 要遵守 ② 当前异常状态**按实例**存 ③ 链语义与参照一致）、
//! `BC-49` 的异常族（`RAISE_VARARGS` 的 0／1／2 三种形态）、`TS-42`（`BaseException` 层次属 M2）。
//! 处理块派发（`PUSH_EXC_INFO`／`CHECK_EXC_MATCH`／`POP_EXCEPT`／`RERAISE`）是后半，尚未接线。
//!
//! 三条消息都是**实测**的（本机 3.14.4）：
//!
//! ```text
//! TypeError: exceptions must derive from BaseException
//! TypeError: exception causes must derive from BaseException
//! RuntimeError: No active exception to reraise
//! ```

mod common;

use core::ptr::NonNull;

use pyawa_core::{ExceptionObject, ExecError, Header, Instance};

use common::{emit, op, Vm};

fn type_header(instance: &Instance, name: &str) -> NonNull<Header> {
    let ty = instance.type_named(name).unwrap_or_else(|| panic!("{name} 应当已注册"));
    // SAFETY: ty 由注册表持有，存活。
    let header = ty.cast::<Header>();
    // SAFETY: ty 由注册表持有，存活。
    unsafe { instance.incref_object(header.as_ptr()) };
    header
}

/// 最近抛出的异常对象（**借用**）。
fn pending(vm: &Vm) -> &ExceptionObject {
    let raw = vm.instance.pending_exception().expect("应当抛了异常");
    // SAFETY: raw 由实例持有，存活。
    unsafe { &*raw.as_ptr().cast::<ExceptionObject>() }
}

fn pending_type(instance: &Instance) -> String {
    let raw = instance.pending_exception().expect("应当抛了异常");
    // SAFETY: raw 由实例持有，存活。
    let ty = unsafe { raw.as_ref() }.ty();
    // SAFETY: 同上。
    unsafe { ty.as_ref() }.name().to_owned()
}

#[test]
fn exception_hierarchy_matches_the_probe_table() {
    // TS-41／TS-42：整棵 BaseException 树的 `__bases__`／`__mro__` 都要与探测产物一致
    let instance = Instance::new();
    let mut checked = 0;
    for entry in pyawa_core::builtin_types::BUILTIN_TYPES
        .iter()
        .filter(|entry| entry.name == "BaseException" || entry.mro.contains(&"BaseException"))
    {
        let ty = instance
            .type_named(entry.name)
            .unwrap_or_else(|| panic!("{} 应当已注册", entry.name));
        // SAFETY: ty 由注册表持有。
        let object = unsafe { ty.as_ref() };
        let bases: Vec<&str> = object
            .bases()
            .iter()
            .map(|base| {
                // SAFETY: 同上。
                unsafe { base.as_ref() }.name()
            })
            .collect();
        let mro: Vec<&str> = object
            .mro()
            .iter()
            .map(|base| {
                // SAFETY: 同上。
                unsafe { base.as_ref() }.name()
            })
            .collect();
        assert_eq!(bases, entry.bases, "{} 的 __bases__", entry.name);
        assert_eq!(mro, entry.mro, "{} 的 __mro__", entry.name);
        checked += 1;
    }
    assert_eq!(checked, 69, "探测表里异常类有 69 个");

    // 多继承那几支也要走 C3 走对
    let key_error = instance.type_named("KeyError").unwrap();
    let lookup_error = instance.type_named("LookupError").unwrap();
    let exception = instance.type_named("Exception").unwrap();
    assert!(instance.is_subtype(key_error, lookup_error), "KeyError ⊂ LookupError");
    assert!(instance.is_subtype(lookup_error, exception), "LookupError ⊂ Exception");
    assert!(
        !instance.is_subtype(exception, lookup_error),
        "反向不成立"
    );
}

#[test]
fn raise_a_class_instantiates_it() {
    let vm = Vm::new();
    let value_error = type_header(&vm.instance, "ValueError");
    let code = vm.code(
        4,
        0,
        emit(&[
            (op("LOAD_CONST"), 0),
            (op("RAISE_VARARGS"), 1),
            (op("RETURN_VALUE"), 0),
        ]),
        vec![Some(value_error)],
    );
    assert!(matches!(vm.run(&code), Err(ExecError::Raised { .. })));
    assert_eq!(pending_type(&vm.instance), "ValueError");
    assert!(pending(&vm).args().is_empty(), "`raise ValueError` 没有实参");
}

#[test]
fn raise_an_instance_keeps_its_args() {
    let vm = Vm::new();
    let text = vm.instance.alloc(pyawa_core::StrObject::new(
        vm.instance.singletons().str_type(),
        "坏掉了".to_owned(),
    ));
    let value_error = vm.instance.type_named("ValueError").unwrap();
    let exception = vm.instance.alloc(ExceptionObject::new(
        value_error,
        core::cell::RefCell::new(vec![text.into_raw().cast::<Header>()]),
        core::cell::RefCell::new(None),
        core::cell::RefCell::new(None),
        core::cell::Cell::new(false),
        core::cell::RefCell::new(None),
    ));
    let code = vm.code(
        4,
        0,
        emit(&[
            (op("LOAD_CONST"), 0),
            (op("RAISE_VARARGS"), 1),
            (op("RETURN_VALUE"), 0),
        ]),
        vec![Some(exception.into_raw().cast::<Header>())],
    );
    assert!(matches!(vm.run(&code), Err(ExecError::Raised { .. })));
    assert_eq!(pending_type(&vm.instance), "ValueError");
    assert_eq!(pending(&vm).message_with(&vm.instance).as_deref(), Some("坏掉了"));
}

#[test]
fn raise_from_sets_the_cause_and_suppresses_context() {
    let vm = Vm::new();
    let new_error = type_header(&vm.instance, "ValueError");
    let old_error = type_header(&vm.instance, "TypeError");
    let code = vm.code(
        4,
        0,
        emit(&[
            // `raise ValueError from TypeError`：栈上 [异常, 起因]，起因在 TOS
            (op("LOAD_CONST"), 0),
            (op("LOAD_CONST"), 1),
            (op("RAISE_VARARGS"), 2),
            (op("RETURN_VALUE"), 0),
        ]),
        vec![Some(new_error), Some(old_error)],
    );
    assert!(matches!(vm.run(&code), Err(ExecError::Raised { .. })));

    let object = pending(&vm);
    assert_eq!(pending_type(&vm.instance), "ValueError");
    let cause = object.cause().expect("`from` 要设 __cause__");
    // SAFETY: cause 由异常对象持有。
    let cause_type = unsafe { cause.as_ref() }.ty();
    // SAFETY: 同上。
    let cause_type_name = unsafe { cause_type.as_ref() }.name();
    // 实测：起因写成**类**时参照实现会**实例化**它——`raise X from TypeError` 的 `__cause__`
    // 是 `TypeError()`（`repr` 实测如此），所以这里应当看到 `TypeError` 的**实例**
    assert_eq!(
        cause_type_name, "TypeError",
        "起因是异常实例（类的那一形态由参照实现实例化）"
    );
    assert!(object.suppress_context(), "`from` 要置 __suppress_context__");
}

#[test]
fn raise_from_none_suppresses_without_a_cause() {
    let vm = Vm::new();
    let new_error = type_header(&vm.instance, "TypeError");
    let none = vm.instance.own(vm.instance.singletons().none()).into_raw();
    let code = vm.code(
        4,
        0,
        emit(&[
            (op("LOAD_CONST"), 0),
            (op("LOAD_CONST"), 1),
            (op("RAISE_VARARGS"), 2),
            (op("RETURN_VALUE"), 0),
        ]),
        vec![Some(new_error), Some(none)],
    );
    assert!(matches!(vm.run(&code), Err(ExecError::Raised { .. })));
    let object = pending(&vm);
    assert!(object.cause().is_none(), "`from None` 不设 __cause__");
    assert!(object.suppress_context(), "`from None` 要抑制上下文");
}

#[test]
fn raising_a_non_exception_is_a_type_error() {
    let vm = Vm::new();
    let code = vm.code(
        4,
        0,
        emit(&[
            (op("LOAD_CONST"), 0),
            (op("RAISE_VARARGS"), 1),
            (op("RETURN_VALUE"), 0),
        ]),
        vec![Some(vm.constant(1))],
    );
    assert!(matches!(vm.run(&code), Err(ExecError::Raised { .. })));
    assert_eq!(pending_type(&vm.instance), "TypeError");
    assert_eq!(
        pending(&vm).message_with(&vm.instance).as_deref(),
        Some("exceptions must derive from BaseException")
    );
}

#[test]
fn bare_raise_without_an_active_exception_is_a_runtime_error() {
    let vm = Vm::new();
    let code = vm.code(
        2,
        0,
        emit(&[(op("RAISE_VARARGS"), 0), (op("RETURN_VALUE"), 0)]),
        Vec::new(),
    );
    assert!(matches!(vm.run(&code), Err(ExecError::Raised { .. })));
    assert_eq!(pending_type(&vm.instance), "RuntimeError");
    assert_eq!(
        pending(&vm).message_with(&vm.instance).as_deref(),
        Some("No active exception to reraise")
    );
}

#[test]
fn exception_state_is_per_instance() {
    // BC-60 ②：当前异常状态**按实例**存，禁止进程级全局
    let left = Vm::new();
    let right = Vm::new();
    let value_error = type_header(&left.instance, "ValueError");
    let code = left.code(
        4,
        0,
        emit(&[
            (op("LOAD_CONST"), 0),
            (op("RAISE_VARARGS"), 1),
            (op("RETURN_VALUE"), 0),
        ]),
        vec![Some(value_error)],
    );
    assert!(matches!(left.run(&code), Err(ExecError::Raised { .. })));

    assert!(left.instance.pending_exception().is_some());
    assert!(
        right.instance.pending_exception().is_none(),
        "另一个实例不该看见这次抛出"
    );

    // 压入／弹出走的是实例自己的状态
    let current = left.instance.pending_exception().unwrap();
    // SAFETY: current 由左实例持有。
    unsafe { left.instance.incref_object(current.as_ptr()) };
    left.instance.push_exception(current);
    assert_eq!(left.instance.current_exception(), Some(current));
    assert!(left.instance.pop_exception().is_some());
    assert!(left.instance.current_exception().is_none());
    // SAFETY: 弹出交出的是一份新引用。
    unsafe { left.instance.release_object(current.as_ptr()) };
}

// ---- 可观察属性（`T-BC-22` 的观察面；形状逐条实测）----

/// 造一个异常实例（给定已经造好的实参），返回它的指针。
fn make_exception_with(
    vm: &Vm,
    class: &str,
    values: Vec<NonNull<Header>>,
) -> NonNull<Header> {
    let ty = vm.instance.type_named(class).expect("异常类已登记");
    let object = vm.instance.alloc(ExceptionObject::new(
        ty,
        core::cell::RefCell::new(values),
        core::cell::RefCell::new(None),
        core::cell::RefCell::new(None),
        core::cell::Cell::new(false),
        core::cell::RefCell::new(None),
    ));
    object.into_raw().cast::<Header>()
}

/// 同上，实参是若干字符串。
fn make_exception(vm: &Vm, class: &str, args: &[&str]) -> NonNull<Header> {
    let values: Vec<NonNull<Header>> = args
        .iter()
        .map(|text| vm.instance.new_str(text).cast::<Header>())
        .collect();
    make_exception_with(vm, class, values)
}

fn attr(vm: &Vm, object: NonNull<Header>, name: &str) -> NonNull<Header> {
    pyawa_core::attribute_read(&vm.instance, object, name).expect("属性应当可读")
}

#[test]
fn args_is_a_cached_tuple() {
    let vm = Vm::new();
    let exception = make_exception(&vm, "ValueError", &["a", "b"]);
    let args = attr(&vm, exception, "args");
    // 是 tuple，且内容是两段文本
    assert_eq!(
        vm.instance.type_of(args),
        vm.instance.type_named("tuple").unwrap(),
        "实测：`e.args` 是 tuple"
    );
    let items = vm.instance.tuple_items(args).expect("tuple");
    assert_eq!(items.len(), 2);
    // 实测：`e.args is e.args` 为真 ⇒ 必须**按实例缓存**（不是每次现造）
    let again = attr(&vm, exception, "args");
    assert_eq!(again, args, "`e.args is e.args`（实测为真）");
    // SAFETY: 本测试持有这些引用。
    unsafe {
        vm.instance.release_object(args.as_ptr());
        vm.instance.release_object(again.as_ptr());
        vm.instance.release_object(exception.as_ptr());
    }
}

#[test]
fn an_empty_args_is_still_a_tuple() {
    let vm = Vm::new();
    let exception = make_exception(&vm, "ValueError", &[]);
    let args = attr(&vm, exception, "args");
    let items = vm.instance.tuple_items(args).expect("tuple");
    assert!(items.is_empty(), "实测：`ValueError().args` 是空 tuple");
    // SAFETY: 本测试持有这些引用。
    unsafe {
        vm.instance.release_object(args.as_ptr());
        vm.instance.release_object(exception.as_ptr());
    }
}

#[test]
fn chain_attributes_default_to_none_and_false() {
    let vm = Vm::new();
    let exception = make_exception(&vm, "ValueError", &["x"]);
    for name in ["__cause__", "__context__"] {
        let value = attr(&vm, exception, name);
        assert_eq!(
            vm.instance.type_of(value),
            vm.instance.singletons().none_type(),
            "新造的异常 {name} 是 None（实测）"
        );
        // SAFETY: 本测试持有。
        unsafe { vm.instance.release_object(value.as_ptr()) };
    }
    let suppress = attr(&vm, exception, "__suppress_context__");
    assert_eq!(vm.instance.int_value(suppress), Some(0), "默认 False（实测）");
    // 未抛过的异常 `__traceback__` 是 None（实测）；抛过之后参照实现给 traceback 对象
    let traceback = attr(&vm, exception, "__traceback__");
    assert_eq!(
        vm.instance.type_of(traceback),
        vm.instance.singletons().none_type()
    );
    // SAFETY: 本测试持有。
    unsafe {
        vm.instance.release_object(suppress.as_ptr());
        vm.instance.release_object(traceback.as_ptr());
        vm.instance.release_object(exception.as_ptr());
    }
}

#[test]
fn an_unknown_attribute_is_an_attribute_error() {
    let vm = Vm::new();
    let exception = make_exception(&vm, "ValueError", &["x"]);
    let error = pyawa_core::attribute_read(&vm.instance, exception, "__nosuch__")
        .expect_err("未知属性应当报错");
    let _ = error;
    let (type_name, message) = vm.pending_exception().expect("应当有异常");
    assert_eq!(type_name, "AttributeError");
    assert_eq!(
        message.as_deref(),
        Some("'ValueError' object has no attribute '__nosuch__'"),
        "实测原话"
    );
    // SAFETY: 本测试持有。
    unsafe { vm.instance.release_object(exception.as_ptr()) };
}

#[test]
fn the_empty_args_tuple_identity() {
    // 参照实现里 `()` 是单例：`ValueError().args is ()` 为真。
    // **`OM-23` 新增条款**（`MS-19` 判为"可观察语义 ⇒ 必须修"）：空元组**必须**是单例
    // ⇒ 原来的 `DIV-7` 已修并撤出差异清单。
    let vm = Vm::new();
    let first = vm.instance.new_tuple(Vec::new());
    let second = vm.instance.new_tuple(Vec::new());
    assert_eq!(
        first, second,
        "OM-23：空元组必须是单例（`() is ()` 为真）"
    );
    // SAFETY: 本测试持有这两个引用。
    unsafe {
        vm.instance.release_object(first.as_ptr());
        vm.instance.release_object(second.as_ptr());
    }
}

// ---- `T-BC-22` 的**行为夹具**：手搭等价程序 ↔ 参照导出的可观察值 ----
//
// 期望值来自 `tests/fixture-exceptions-3.14.json`（`tools/gen_exception_fixture.py` 从参照
// 实现导出）——**禁止**在这里手写期望值。两边各用各的方式到达"同一个情形"：
// 参照跑真 Python，我们跑手搭的字节码。

use common::{assemble_labeled, varint, Item, Json};

/// 逐字段比对两个情形（**与键序无关**：夹具用 `sort_keys` 导出，我们按写入顺序构造）。
fn assert_same_case(observed: &Json, expected: &Json, case: &str) {
    let fields = [
        "type",
        "args",
        "str",
        "repr",
        "cause",
        "context",
        "suppress_context",
    ];
    for field in fields {
        assert_eq!(
            observed.key(field),
            expected.key(field),
            "情形 {case} 的 {field} 与参照不一致"
        );
    }
}

/// 读一个情形在夹具里的期望值。
fn fixture_case(name: &str) -> Json {
    common::parse(include_str!("fixture-exceptions-3.14.json"))
        .key("cases")
        .key(name)
        .clone()
}

fn header_of(object: NonNull<Header>) -> NonNull<pyawa_core::TypeObject> {
    // SAFETY: 调用方保证 object 存活。
    unsafe { object.as_ref() }.ty()
}

/// 把当前挂起的异常（`BC-60`：异常状态按实例存放）写成与夹具同形的结构。
fn describe_pending(vm: &Vm) -> Json {
    let raw = vm.instance.pending_exception().expect("应当抛了异常");
    // SAFETY: raw 由实例持有，存活。
    let object = unsafe { &*raw.as_ptr().cast::<ExceptionObject>() };
    let name_of = |value: Option<NonNull<Header>>| -> Json {
        match value {
            // SAFETY: 链上的对象由异常对象持有，存活；类型名由注册表持有。
            Some(inner) => Json::Str(unsafe { header_of(inner).as_ref() }.name().to_owned()),
            None => Json::Null,
        }
    };
    let args: Vec<Json> = object
        .args()
        .iter()
        .map(|argument| Json::Str(vm.instance.object_repr(*argument).expect("异常实参的 repr")))
        .collect();
    Json::Obj(vec![
        ("type".to_owned(), Json::Str(pending_type(&vm.instance))),
        ("args".to_owned(), Json::Arr(args)),
        ("str".to_owned(), Json::Str(vm.instance.object_str(raw).expect("str"))),
        ("repr".to_owned(), Json::Str(vm.instance.object_repr(raw).expect("repr"))),
        ("cause".to_owned(), name_of(object.cause())),
        ("context".to_owned(), name_of(object.context())),
        ("suppress_context".to_owned(), Json::Bool(object.suppress_context())),
    ])
}

/// 造一段"try 体抛 `body`、处理块里做 `handler`"的程序（异常表按 `BC-54` 编码）。
fn handler_program(
    body: NonNull<Header>,
    handler: Vec<Item>,
    extra_consts: Vec<Option<NonNull<Header>>>,
) -> (Vec<u8>, Vec<u8>, Vec<Option<NonNull<Header>>>) {
    let mut items = vec![
        Item::Instr(op("RESUME"), 0),
        Item::Label("try_start"),
        Item::Instr(op("LOAD_CONST"), 0),
        Item::Instr(op("RAISE_VARARGS"), 1),
        Item::Label("try_end"),
        Item::Label("handler"),
        Item::Instr(op("PUSH_EXC_INFO"), 0),
    ];
    items.extend(handler);
    let (bytes, labels) = assemble_labeled(&items);
    let offset_of = |name: &str| labels.iter().find(|(label, _)| *label == name).unwrap().1 / 2;
    let start = offset_of("try_start");
    let mut table = Vec::new();
    varint(start, &mut table);
    varint(offset_of("try_end") - start, &mut table);
    varint(offset_of("handler"), &mut table);
    varint(0, &mut table);
    let mut consts = vec![Some(body)];
    consts.extend(extra_consts);
    (bytes, table, consts)
}

/// 跑一个"处理块里再抛"的情形，返回可观察值。
fn run_handler_case(
    vm: &Vm,
    handler: Vec<Item>,
    extra_consts: Vec<Option<NonNull<Header>>>,
) -> Json {
    let body = make_exception(vm, "KeyError", &["k"]);
    let (bytes, table, consts) = handler_program(body, handler, extra_consts);
    let code = vm.try_code(8, 0, Vec::new(), bytes, consts, table);
    let _ = vm.run(&code);
    describe_pending(vm)
}

#[test]
fn exception_behaviour_matches_the_reference_fixture() {
    // ---- 无链：`raise ValueError(…)` 的 args／str／repr ----
    for (case, args) in [("plain", vec!["x"]), ("two_args", vec!["a", "b"])] {
        let vm = Vm::new();
        let error = make_exception(&vm, "ValueError", &args);
        let code = vm.code(
            4,
            0,
            emit(&[
                (op("LOAD_CONST"), 0),
                (op("RAISE_VARARGS"), 1),
                (op("RETURN_VALUE"), 0),
            ]),
            vec![Some(error)],
        );
        assert!(matches!(vm.run(&code), Err(ExecError::Raised { .. })));
        assert_same_case(&describe_pending(&vm), &fixture_case(case), case);
    }

    // `raise ValueError(7)`：参照的 `args` 是 `['7']`——那是**整数 7 的 repr**，不是字符串
    {
        let vm = Vm::new();
        let error = make_exception_with(
            &vm,
            "ValueError",
            vec![vm.instance.new_int(7).cast::<Header>()],
        );
        let code = vm.code(
            4,
            0,
            emit(&[
                (op("LOAD_CONST"), 0),
                (op("RAISE_VARARGS"), 1),
                (op("RETURN_VALUE"), 0),
            ]),
            vec![Some(error)],
        );
        assert!(matches!(vm.run(&code), Err(ExecError::Raised { .. })));
        assert_same_case(&describe_pending(&vm), &fixture_case("int_arg"), "int_arg");
    }

    // `raise ValueError`（抛**类**）：参照把它实例化成 `ValueError()` ⇒ args 是空元组
    {
        let vm = Vm::new();
        let class = type_header(&vm.instance, "ValueError");
        let code = vm.code(
            4,
            0,
            emit(&[
                (op("LOAD_CONST"), 0),
                (op("RAISE_VARARGS"), 1),
                (op("RETURN_VALUE"), 0),
            ]),
            vec![Some(class)],
        );
        assert!(matches!(vm.run(&code), Err(ExecError::Raised { .. })));
        assert_same_case(&describe_pending(&vm), &fixture_case("no_args"), "no_args");
    }

    // ---- 有链：处理块里再抛 ----
    // 隐式链：`except KeyError: raise ValueError('v')`
    {
        let vm = Vm::new();
        let raised = make_exception(&vm, "ValueError", &["v"]);
        let observed = run_handler_case(
            &vm,
            vec![
                Item::Instr(op("LOAD_CONST"), 1),
                Item::Instr(op("RAISE_VARARGS"), 1),
            ],
            vec![Some(raised)],
        );
        assert_same_case(&observed, &fixture_case("implicit"), "implicit");
    }

    // `finally` 里抛：等价形态就是"异常在飞时抛新异常"（参照的两种情形可观察值相同）
    {
        let vm = Vm::new();
        let raised = make_exception(&vm, "ValueError", &["v"]);
        let observed = run_handler_case(
            &vm,
            vec![
                Item::Instr(op("LOAD_CONST"), 1),
                Item::Instr(op("RAISE_VARARGS"), 1),
            ],
            vec![Some(raised)],
        );
        assert_same_case(&observed, &fixture_case("inside_finally"), "inside_finally");
    }

    // 裸 `raise`（重抛同一个）：`__context__` 应当仍是 `None`（实测）
    {
        let vm = Vm::new();
        let observed = run_handler_case(&vm, vec![Item::Instr(op("RAISE_VARARGS"), 0)], Vec::new());
        assert_same_case(&observed, &fixture_case("reraise_same"), "reraise_same");
    }

    // `raise … from <起因>`：起因就是**正在处理的那个**异常 ⇒ cause 与 context 都是 KeyError
    {
        let vm = Vm::new();
        let raised = make_exception(&vm, "ValueError", &["v"]);
        let body = make_exception(&vm, "KeyError", &["k"]);
        let (bytes, table, consts) = handler_program(
            body,
            vec![
                Item::Instr(op("LOAD_CONST"), 1), // 新异常
                Item::Instr(op("LOAD_CONST"), 2), // 起因（与在飞的同一个对象）
                Item::Instr(op("RAISE_VARARGS"), 2),
            ],
            vec![Some(raised), Some(body)],
        );
        let code = vm.try_code(8, 0, Vec::new(), bytes, consts, table);
        let _ = vm.run(&code);
        assert_same_case(&describe_pending(&vm), &fixture_case("explicit_cause"), "explicit_cause");
    }

    // `raise … from None`：cause 为 None、suppress 为真、context 仍指向在飞的那个
    {
        let vm = Vm::new();
        let raised = make_exception(&vm, "ValueError", &["v"]);
        let none = vm.instance.new_none();
        let (bytes, table, consts) = handler_program(
            make_exception(&vm, "KeyError", &["k"]),
            vec![
                Item::Instr(op("LOAD_CONST"), 1),
                Item::Instr(op("LOAD_CONST"), 2),
                Item::Instr(op("RAISE_VARARGS"), 2),
            ],
            vec![Some(raised), Some(none)],
        );
        let code = vm.try_code(8, 0, Vec::new(), bytes, consts, table);
        let _ = vm.run(&code);
        assert_same_case(&describe_pending(&vm), &fixture_case("from_none"), "from_none");
    }
}


/// 跑一段**编出来的**源码（装好内建），返回执行结果。
fn run_source(
    vm: &Vm,
    source: &str,
) -> Result<(), ExecError> {
    use pyawa_core::compile::{compile, instantiate, CheckTier, Mode};
    use pyawa_core::Frame;
    let unit = compile(source, "<t>", Mode::PurePython, CheckTier::Shallow, 0)
        .unwrap_or_else(|error| panic!("编不过：{error:?}"));
    let code = instantiate(&vm.instance, &unit);
    let namespace = vm.instance.new_dict();
    let module_name = vm.instance.new_str("__main__");
    vm.instance.dict_set(namespace, "__name__", module_name);
    // SAFETY: namespace 由本测试持有，存活到执行结束。
    unsafe { vm.instance.incref_object(namespace.as_ptr()) };
    let frame = Frame::for_code_with_namespace(vm.frame_type, &code, namespace);
    let frame = vm.instance.alloc(frame);
    pyawa_core::execute(&vm.instance, &frame).map(|_| ())
}

/// **`try`／`except` 端到端**（第 224 轮）：编译器发射 ＋ `BC-54` 异常表派发 ＋ 处理块。
/// 内建层要装（否则 `ZeroDivisionError`／`ValueError` 这类**名字**解析不到）。
#[test]
fn compiled_try_except_catches_by_type() {
    let vm = Vm::new();
    let builtins = vm.instance.new_dict();
    for name in ["ZeroDivisionError", "ValueError", "KeyError"] {
        let value = vm
            .instance
            .type_value(vm.instance.type_named(name).expect("内建表里应当有"));
        vm.instance.dict_set(builtins, name, value);
    }
    vm.instance.set_builtins(Some(builtins));

    // 类型匹配 ⇒ 接住，跑完没有异常外泄
    run_source(
        &vm,
        "try:\n    raise ValueError(1)\nexcept ValueError:\n    pass\n",
    )
    .expect("`except ValueError:` 应当接住");
    // 运行期真的抛（`1 // 0`）也要接住
    run_source(
        &vm,
        "try:\n    x = 1 // 0\nexcept ZeroDivisionError:\n    pass\n",
    )
    .expect("`except ZeroDivisionError:` 应当接住 `1 // 0`");
    // 第一个处理块不匹配 ⇒ 落到第二个
    run_source(
        &vm,
        "try:\n    raise KeyError('k')\nexcept ValueError:\n    pass\nexcept KeyError:\n    pass\n",
    )
    .expect("第二个处理块应当接住");
    // `as` 名可用（体里读它）
    run_source(
        &vm,
        "try:\n    raise ValueError('boom')\nexcept ValueError as error:\n    message = error\n",
    )
    .expect("`as` 名应当可用");
    // **不匹配** ⇒ 异常继续外泄
    let leaked = run_source(
        &vm,
        "try:\n    raise KeyError('k')\nexcept ValueError:\n    pass\n",
    );
    assert!(
        matches!(leaked, Err(ExecError::Raised { .. })),
        "类型不匹配时应当外泄，实际 {leaked:?}"
    );
    // 体里没抛 ⇒ 处理块不跑（用一个会爆的名字当哨兵：真跑了就会 `NameError`）
    run_source(
        &vm,
        "try:\n    x = 1\nexcept ValueError:\n    y = absolutely_undefined_name\n",
    )
    .expect("没异常时处理块不应当执行");
}

/// 把一次调用的结果读成异常消息（不是 `Raised` 就 panic）。
fn raised_message(instance: &Instance, outcome: Result<NonNull<Header>, ExecError>) -> String {
    match outcome {
        Err(ExecError::Raised { exception }) => {
            // SAFETY: exception 由异常机制持有，存活。
            unsafe { &*exception.get().as_ptr().cast::<ExceptionObject>() }
                .message_with(instance)
                .unwrap_or_default()
        }
        other => panic!("应当抛异常，实际 {other:?}"),
    }
}

/// **`BaseException.with_traceback(tb, /)`**（task-24 扩；参照 3.14.4 实测）：
/// `e.with_traceback(None) is e` ✓、`e.__traceback__` 变 `None` ✓；0／2 参、关键字、
/// 非 traceback 的 `TypeError` 文案逐条照参照 ✓（本层 traceback 对象只做最小档 ✓）。
#[test]
fn exceptions_expose_with_traceback_like_the_reference() {
    let instance = Instance::new();
    let value_error = instance.type_value(instance.type_named("ValueError").expect("已注册"));
    let boom = instance.new_str("boom");
    let error = pyawa_core::call_value(&instance, value_error, &[boom], &[])
        .expect("ValueError('boom') 应当成功");
    let method = pyawa_core::attribute_read(&instance, error, "with_traceback")
        .expect("异常实例应当有 with_traceback");
    let none = instance.singletons().none();
    // 成功档：返回 self，且 `__traceback__` 置成 None。
    let result = pyawa_core::call_value(&instance, method, &[none], &[])
        .expect("with_traceback(None) 应当成功");
    assert_eq!(result, error, "with_traceback 应当返回 self");
    let traceback = pyawa_core::attribute_read(&instance, error, "__traceback__")
        .expect("异常实例应当有 __traceback__");
    assert_eq!(traceback, none, "__traceback__ 应当被设成 None");
    // 0 参／2 参的文案（参照逐字）。
    assert_eq!(
        raised_message(&instance, pyawa_core::call_value(&instance, method, &[], &[])),
        "BaseException.with_traceback() takes exactly one argument (0 given)"
    );
    assert_eq!(
        raised_message(
            &instance,
            pyawa_core::call_value(&instance, method, &[none, none], &[])
        ),
        "BaseException.with_traceback() takes exactly one argument (2 given)"
    );
    // 关键字实参。
    let key = instance.new_str("tb");
    assert_eq!(
        raised_message(
            &instance,
            pyawa_core::call_value(&instance, method, &[], &[(key, none)])
        ),
        "BaseException.with_traceback() takes no keyword arguments"
    );
    // 非 traceback／None。
    let one = instance.new_int(1);
    assert_eq!(
        raised_message(&instance, pyawa_core::call_value(&instance, method, &[one], &[])),
        "__traceback__ must be a traceback or None"
    );
    // SAFETY: 这些引用都由本测试持有。
    unsafe {
        for value in [result, traceback, method, error, boom, value_error, key, one] {
            instance.release_object(value.as_ptr());
        }
    }
}

/// `snapshot()`：把**当前处理中的异常**的类型名交回脚本（`sys.exc_info()` 的核心面观察窗 ✓）。
fn snapshot_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Ok(match instance.current_exception() {
        Some(value) => instance.new_str(&instance.type_name(instance.type_of(value))),
        None => instance.new_str("None"),
    })
}

/// 跑一段编出来的源码，成功时交回**命名空间**（读脚本里存的观测值用）。
fn run_source_namespace(vm: &Vm, source: &str) -> Result<NonNull<Header>, ExecError> {
    use pyawa_core::compile::{compile, instantiate, CheckTier, Mode};
    use pyawa_core::Frame;
    let unit = compile(source, "<t>", Mode::PurePython, CheckTier::Shallow, 0)
        .unwrap_or_else(|error| panic!("编不过：{error:?}"));
    let code = instantiate(&vm.instance, &unit);
    let namespace = vm.instance.new_dict();
    let module_name = vm.instance.new_str("__main__");
    vm.instance.dict_set(namespace, "__name__", module_name);
    // SAFETY: namespace 由本函数持有，帧接手一份引用。
    unsafe { vm.instance.incref_object(namespace.as_ptr()) };
    let frame = Frame::for_code_with_namespace(vm.frame_type, &code, namespace);
    let frame = vm.instance.alloc(frame);
    pyawa_core::execute(&vm.instance, &frame).map(|_| namespace)
}

fn namespace_text(vm: &Vm, namespace: NonNull<Header>, name: &str) -> String {
    let value = vm
        .instance
        .dict_get(namespace, name)
        .unwrap_or_else(|| panic!("命名空间里应当有 {name}"));
    vm.instance.text_value(value).expect("应当是 str")
}

/// **`BC-60` ② 的"当前处理中的异常"**（task-26）：`sys.exc_info()`／`sys.exception()` 的底座。
///
/// 关键点：嵌套 handler 退出后必须**恢复外层**、最外层退出后必须**回到无异常** ✓。
/// 先前 `PUSH_EXC_INFO` 用"偷看"再 push ✗ ⇒ 每层嵌套 handler 多留一层重复 ✗ ⇒
/// `sys.exc_info()` 在"handler 里再套 try/except"之后仍报旧异常（实测 `ValueError` 泄漏 ✓）。
#[test]
fn current_exception_state_tracks_nested_handlers() {
    let vm = Vm::new();
    let builtins = vm.instance.new_dict();
    for name in ["ValueError", "KeyError", "ZeroDivisionError"] {
        let value = vm
            .instance
            .type_value(vm.instance.type_named(name).expect("内建表里应当有"));
        vm.instance.dict_set(builtins, name, value);
    }
    let native = vm
        .instance
        .alloc(pyawa_core::BuiltinFunctionObject::new(
            vm.instance
                .type_named("builtin_function_or_method")
                .expect("builtin_function_or_method 已登记"),
            "snapshot",
            core::cell::Cell::new(snapshot_native as pyawa_core::NativeFn),
        ));
    vm.instance
        .dict_set(builtins, "snapshot", native.as_ptr().cast::<Header>());
    vm.instance.set_builtins(Some(builtins));

    let namespace = run_source_namespace(
        &vm,
        r#"
try:
    raise ValueError("outer")
except ValueError:
    outer = snapshot()
    try:
        raise KeyError("inner")
    except KeyError:
        inner = snapshot()
    after_inner = snapshot()
after_all = snapshot()
"#,
    )
    .expect("应当跑得起来");
    assert_eq!(namespace_text(&vm, namespace, "outer"), "ValueError", "外层 handler 里应当看到外层异常");
    assert_eq!(namespace_text(&vm, namespace, "inner"), "KeyError", "内层 handler 里应当看到内层异常");
    assert_eq!(
        namespace_text(&vm, namespace, "after_inner"),
        "ValueError",
        "内层 handler 退出后应当恢复外层异常"
    );
    assert_eq!(
        namespace_text(&vm, namespace, "after_all"),
        "None",
        "最外层 handler 退出后应当回到无异常"
    );
    // 直接核对 VM 状态：跑完之后异常栈必须为空 ✓。
    assert!(
        vm.instance.current_exception().is_none(),
        "脚本跑完后 `exception_state` 应当是空的（PUSH/POP 配对 ✓）"
    );
}

/// **处理块"出口清理"的异常表区间**（2026-11-14 真 bug 修 ✗）：`except: break` 的出口会
/// **就地重放"循环余部"副本**；区间若把副本圈进来，副本里再抛的异常会被派发到清理块
/// （`depth` 比实际栈深浅一格）⇒ `帧操作失败：StackUnderflow`。
///
/// 最小复现（本机实测）：`while True: try: … except StopIteration: break` 之后接一个
/// `try/except`，再让另一个生成器耗尽且**不捕获** StopIteration ⇒ 旧代码报
/// `Frame(StackUnderflow)`、参照报未捕获 `StopIteration`。
#[test]
fn handler_exit_cleanup_region_does_not_swallow_replayed_rest() {
    let vm = Vm::new();
    let builtins = vm.instance.new_dict();
    for name in ["StopIteration", "ValueError"] {
        let value = vm
            .instance
            .type_value(vm.instance.type_named(name).expect("内建表里应当有"));
        vm.instance.dict_set(builtins, name, value);
    }
    vm.instance.set_builtins(Some(builtins));
    let outcome = run_source(
        &vm,
        r#"
def gen():
    yield 1

g = gen()
while True:
    try:
        g.send(None)
    except StopIteration:
        break

try:
    x = 1
except ValueError:
    pass

h = gen()
h.send(None)
h.send(None)
"#,
    );
    match outcome {
        Err(ExecError::Raised { exception }) => {
            // SAFETY: exception 由实例持有，存活。
            let ty = unsafe { exception.get().as_ref() }.ty();
            // SAFETY: ty 由注册表持有。
            assert_eq!(
                unsafe { ty.as_ref() }.name(),
                "StopIteration",
                "未捕获的应当是 StopIteration"
            );
        }
        other => panic!("参照行为是未捕获 StopIteration，而不是 {other:?}"),
    }
}
