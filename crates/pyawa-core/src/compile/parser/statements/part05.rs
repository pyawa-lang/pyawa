// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) fn eg_subscript(object: Expression, index: i64, span: Span) -> Expression {
    Expression::Subscript(
        Box::new(object),
        Box::new(Expression::Int(index, span)),
        span,
    )
}

pub(crate) fn eg_is_none(value: Expression, span: Span) -> Expression {
    Expression::Compare(
        Box::new(value),
        CompareOperator::Is,
        Box::new(eg_none_expression(span)),
        span,
    )
}

pub(crate) fn eg_not(value: Expression, span: Span) -> Expression {
    Expression::Not(Box::new(value), span)
}

pub(crate) fn eg_assign(target: &str, value: Expression, span: Span) -> Statement {
    Statement::Assign {
        target: target.to_owned(),
        target_span: span,
        value,
        span,
    }
}

pub(crate) fn eg_if(condition: Expression, then_body: Vec<Statement>, span: Span) -> Statement {
    Statement::If {
        span,
        condition,
        then_body,
        else_body: Vec::new(),
    }
}

/// 纯位置生成的临时名后缀（同一文件里 `line_start`＋`col_start` 唯一 ✓）。
pub(crate) fn eg_temporary_name(tag: &str, kind: &str) -> String {
    format!("__pyawa_eg_{kind}_{tag}__")
}

/// `try/except*` 的**降糖**（形状见本节文件头注释 ✓）。
pub(crate) fn desugar_except_star(
    body: Vec<Statement>,
    handlers: Vec<Handler>,
    else_body: Vec<Statement>,
    finally_body: Vec<Statement>,
    span: Span,
    tag: &str,
) -> Vec<Statement> {
    let exc_name = eg_temporary_name(tag, "exc");
    let rest_name = eg_temporary_name(tag, "rest");
    let match_name = eg_temporary_name(tag, "match");
    let pair_name = eg_temporary_name(tag, "pair");
    let condition_name = eg_temporary_name(tag, "cond");
    let mut chain: Vec<Statement> = Vec::new();
    // ① 非异常组 ⇒ 包成组（`Exception` 叶子 ⇒ `ExceptionGroup`；否则 `BaseExceptionGroup` ✓）。
    let wrap = Expression::Conditional {
        condition: Box::new(eg_call(
            eg_name_expression("isinstance", span),
            vec![
                eg_name_expression(&exc_name, span),
                eg_name_expression("Exception", span),
            ],
            span,
        )),
        then_value: Box::new(eg_call(
            eg_name_expression("ExceptionGroup", span),
            vec![
                Expression::Str(String::new(), span),
                Expression::List(vec![eg_name_expression(&exc_name, span)], span),
            ],
            span,
        )),
        else_value: Box::new(eg_call(
            eg_name_expression("BaseExceptionGroup", span),
            vec![
                Expression::Str(String::new(), span),
                Expression::List(vec![eg_name_expression(&exc_name, span)], span),
            ],
            span,
        )),
        span,
    };
    chain.push(eg_if(
        eg_not(
            eg_call(
                eg_name_expression("isinstance", span),
                vec![
                    eg_name_expression(&exc_name, span),
                    eg_name_expression("BaseExceptionGroup", span),
                ],
                span,
            ),
            span,
        ),
        vec![eg_assign(&exc_name, wrap.clone(), span)],
        span,
    ));
    // ② rest = exc
    chain.push(eg_assign(&rest_name, eg_name_expression(&exc_name, span), span));
    // ③ 逐条 `except*`：split 出匹配组、绑定、跑体、把剩余留给下一条。
    for handler in handlers {
        let Handler {
            type_,
            name,
            body: handler_body,
            ..
        } = handler;
        let Some(type_) = type_ else {
            continue;
        };
        // **条件表达式总要���值一次**（参照实测：即使 `rest` 已空、后续子句的
        // `except* matcher()` 仍会被求值一次 ✓ —— 先前整段包在 `if rest is not None` 里 ⇒ 漏求值 ✗）。
        chain.push(eg_assign(&condition_name, type_, span));
        let mut guard_body: Vec<Statement> = Vec::new();
        guard_body.push(eg_assign(
            &pair_name,
            eg_call(
                eg_attribute(eg_name_expression(&rest_name, span), "split", span),
                vec![eg_name_expression(&condition_name, span)],
                span,
            ),
            span,
        ));
        guard_body.push(eg_assign(
            &match_name,
            eg_subscript(eg_name_expression(&pair_name, span), 0, span),
            span,
        ));
        guard_body.push(eg_assign(
            &rest_name,
            eg_subscript(eg_name_expression(&pair_name, span), 1, span),
            span,
        ));
        let mut match_body: Vec<Statement> = Vec::new();
        if let Some(name) = name {
            match_body.push(eg_assign(&name, eg_name_expression(&match_name, span), span));
        }
        // **让处理块体里的 `sys.exception()` 看到"匹配出的子组"**（参照口径 ✓）：普通
        // `except` 的体里 `sys.exception()` 是刚捕到的异常；`except*` 里则应等于绑定给
        // `as e` 的那个匹配组（`test_except_star` 的 `assertEqual(sys.exception(), match)` ✓）。
        // 降糖做法：把体包进 `try: raise <match> except BaseException: 体` —— 体运行期间
        // 当前异常就是 `<match>`，体结束/抛出后自动恢复 ✓。
        let wrapped_body = vec![Statement::Try {
            body: vec![Statement::Raise {
                value: Some(eg_name_expression(&match_name, span)),
                cause: None,
                span,
            }],
            handlers: vec![Handler {
                type_: None,
                name: None,
                body: handler_body,
                span,
            }],
            else_body: Vec::new(),
            finally_body: Vec::new(),
            span,
        }];
        match_body.extend(wrapped_body);
        guard_body.push(eg_if(
            eg_not(eg_is_none(eg_name_expression(&match_name, span), span), span),
            match_body,
            span,
        ));
        chain.push(eg_if(
            eg_not(eg_is_none(eg_name_expression(&rest_name, span), span), span),
            guard_body,
            span,
        ));
    }
    // ④ 剩余未处理的叶子 ⇒ 成组重抛（`split` 保结构／保消息 ✓）。
    chain.push(eg_if(
        eg_not(eg_is_none(eg_name_expression(&rest_name, span), span), span),
        vec![Statement::Raise {
            value: Some(eg_name_expression(&rest_name, span)),
            cause: None,
            span,
        }],
        span,
    ));
    vec![Statement::Try {
        body,
        handlers: vec![Handler {
            type_: None,
            name: Some(exc_name),
            body: chain,
            span,
        }],
        else_body,
        finally_body,
        span,
    }]
}
