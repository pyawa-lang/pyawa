/// 生成代码里每个值对：`(载荷, 种类字)`。
struct Vars {
    local_payload: Vec<Variable>,
    local_kind: Vec<Variable>,
    stack_payload: Vec<Variable>,
    stack_kind: Vec<Variable>,
    out: Variable,
    globals: Variable,
    code: Variable,
    ctx: Variable,
    interrupt: Variable,
}

