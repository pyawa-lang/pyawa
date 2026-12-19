// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **类体私有名改写**（CPython 的 private name mangling；`task-5`／缺口 1）。
//!
//! 动因：`Lib/asyncio/futures.py` 的类体写 `__asyncio_awaited_by = None`、方法里写
//! `self.__asyncio_awaited_by`；CPython 在**编译期**把两者都文本改写成
//! `_Future__asyncio_awaited_by` ⇒ 两边对得上。本层先前没实现 ⇒ 方法里读的是另一个名字 ⇒
//! `AttributeError: 'Task' object has no attribute '_Future__asyncio_awaited_by'`。
//!
//! # 规则（**全部用本机 `python3` 3.14.4 实测校准**，不凭记忆）
//!
//! 在**类定义内**（类体 ＋ 其方法体／嵌套函数体／lambda／推导式；嵌套 `class` 用**它自己的**
//! 类名）：形如 `__spam`（**至少两个前导下划线、不以两个下划线结尾**）的**标识符**文本替换为
//! `_<类名去前导下划线>__spam`（去掉 `__spam` 的两个前导下划线再接上）。
//!
//! 实测要点（`dis`／运行期逐例核对）：
//! - `__x_` **改写**（`class C: __x_ = 1` ⇒ `_C__x_`）；`__x__`／`__f___`（≥2 尾随）**不改写**；
//!   `_x`／`___x`（3 前导）按同一把尺子：`___a` ⇒ `_C___a`（只去两个前导）；
//! - 类名前导下划线**全剥掉**：`class _Foo: __x` ⇒ `_Foo__x`；`class __A_: __w` ⇒ `_A___w`；
//!   类名全是下划线（`__`／`___`）⇒ 该类体**不改写**；
//! - 改写范围：变量名（load/store/del）、**属性名**（`self.__x` 的 `LOAD_ATTR`／`STORE_ATTR`）、
//!   形参／`*args`／`**kw` 名、`global`／`nonlocal` 列表、`import`／`from … import` 的模块名与
//!   成员名（实测 CPython 连 `IMPORT_NAME`／`IMPORT_FROM` 的 name 都改写）、match 捕获名；
//! - **不改**：关键字实参名（`f(__x=1)`）、match 类模式的 keyword 名（`case C(__x=1)`）、
//!   字符串内容、`__dunder__`、def／class 的 **code 名／qualname**（实测 `def __m` 的
//!   `co_name` 仍是 `__m`、绑定名才是 `_C__m`）。
//!
//! # 实现位置
//!
//! 在 **parse 之后、typecheck／符号分析／发射之前**对 AST 做**一次**文本改写：
//!
//! - 下游（`symbols` 的探针编译／闭包分析、`co_names`／`co_varnames`／`co_cellvars`／
//!   `co_freevars`、注解单元）都只看到改写后的名字 ⇒ **一处改写、处处一致** ✓；
//! - 不允许运行期特判（本模块不产出任何执行期指令）。
//!
//! 唯一保留源码原名的地方：
//! - `def`／`class`／`type` 的 `name`（code 名／qualname／类名常量）——改写后的绑定名单独放
//!   `binding` 字段（发射器存名字时用它）；
//! - `__static_attributes__`：CPython 收集的是**源码原名**（实测
//!   `class C: def m(self): self.__p = 1` ⇒ `C.__static_attributes__ == ('__p',)`），
//!   所以 `symbols::collect_static_attributes` 用类前缀把 `_C__p` 还原回 `__p`；
//! - PEP 695 的**类型参数名**：CPython 的 `__type_params__` 显示名是源码名（实测
//!   `class G[__T]` 的 `G.__type_params__[0].__name__ == '__T'`），而它内部的 cell 名是改写的
//!   `_G__T`。本层类型参数在内部沿用源码名 ⇒ 用一个「免改写名单」把该作用域里对这些名字的
//!   引用也保持源码名（内部自洽；与参照的差别只在 `co_cellvars` 里的内部名，行为一致）。

#[cfg(test)]
mod tests {
    use super::{class_prefix, Context};

    #[test]
    fn mangle_rules_match_cpython() {
        let cases = [
            ("C", "__x", Some("_C__x")),
            ("_Foo", "__x", Some("_Foo__x")),
            ("__A_", "__w", Some("_A___w")),
            ("C", "__x_", Some("_C__x_")),
            ("C", "__x__", None),
            ("C", "__f___", None),
            ("C", "___a", Some("_C___a")),
            ("C", "____b", Some("_C____b")),
            ("C", "_x", None),
            ("C", "__", None),
            ("__", "__x", None),
            ("___", "__x", None),
            ("____", "__u", None),
        ];
        for (class, name, expected) in cases {
            let context = Context {
                prefix: class_prefix(class),
                exempt: Vec::new(),
            };
            assert_eq!(
                context.mangle(name),
                expected.map_or_else(|| name.to_owned(), str::to_owned),
                "class={class} name={name}"
            );
        }
    }

    /// **code 名／qualname 保持源码名、绑定名改写**（实测参照：`def __m` 的 `co_name == "__m"`、
    /// `co_qualname == "M.__m"`，而类体 `co_names` 里是 `_M__m`）。
    #[test]
    fn compiled_class_keeps_code_names_raw_and_mangles_bindings() {
        use crate::compile::{self, CheckTier, CompiledUnit, Constant, Mode};

        fn code_constants(unit: &CompiledUnit) -> Vec<&CompiledUnit> {
            unit.constants
                .iter()
                .filter_map(|constant| match constant {
                    Constant::Code(nested) => Some(nested.as_ref()),
                    _ => None,
                })
                .collect()
        }

        let source = r#"class M:
    __x = 1
    def __m(self, __a):
        return self.__x
"#;
        let unit = compile::compile(source, "<t>", Mode::PurePython, CheckTier::Shallow, 0)
            .expect("编译");
        let class = code_constants(&unit)
            .into_iter()
            .find(|unit| unit.name == "M")
            .expect("M 的类体单元");
        // 类体 co_names 里的**绑定名**已被改写。
        assert!(class.names.iter().any(|name| name == "_M__x"));
        assert!(class.names.iter().any(|name| name == "_M__m"));
        let method = code_constants(class)
            .into_iter()
            .find(|unit| unit.name == "__m")
            .expect("__m 的方法单元");
        assert_eq!(method.name, "__m", "co_name 保持源码名");
        assert_eq!(method.qualname, "M.__m", "co_qualname 保持源码名");
        // 形参名也是改写后的。
        assert_eq!(method.varnames, vec!["self", "_M__a"]);
        // 方法里的 `self.__x`：LOAD_ATTR 取的是改写后的名字（在名字表里）。
        assert!(method.names.iter().any(|name| name == "_M__x"));
    }
}
mod implementation;
pub(crate) use implementation::*;
