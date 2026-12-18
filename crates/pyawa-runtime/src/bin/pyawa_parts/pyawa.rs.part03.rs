/// Unix 与 Windows 跑同一份 CLI（provider 由 `Platform*` 别名选平台实现，`PLAN §12.23`）。
#[cfg(not(target_family = "wasm"))]
fn main() {
    host_cli::run();
}
