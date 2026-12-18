/// **wasm 不用 CLI**：宿主入口是 ABI 导出（`PLAN §12.21` E3）；空 `main` 只为让 workspace 的
/// wasm 构建通过。
#[cfg(target_family = "wasm")]
fn main() {}

