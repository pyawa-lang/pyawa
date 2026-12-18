/// `release_one` 的"正在释放"深度守卫（round 256）：Drop 时把深度减回去（嵌套释放也正确 ✓）。
struct ReleasingGuard<'a> {
    instance: &'a Instance,
}

