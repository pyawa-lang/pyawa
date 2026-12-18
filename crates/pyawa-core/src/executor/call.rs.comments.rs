    // SAFETY: callable 是帧值栈上的存活对象。
    // **W3b**：最高频内建 `len(精确容器)` 的直取快路（不碰通用协议/参数绑定）。
        // SAFETY: 类型刚确认。
                        // SAFETY: 实参由本次调用交出。
    // 本层接线的可调用：函数、**类型对象**（`OM-11` 的 `new` 槽）与**绑定方法**。
    // 内建可调用对象（`builtin_function_or_method`）随后补。
    // `OM-11` 的 `call` 槽：类型自带调用语义（宿主函数一类走这条）
    // SAFETY: callable 是存活对象。
    // **类调用（`C(...)`）与元类型自身调用（`type(x)`）要分开** ✓（第 183 轮实证 ✓）：
    // `C` 的**类型**是元类型 ✓ ⇒ 若照抄元类型的 call 槽 ✗，`C(...)` 会被**劫走** ✗
    //（实测：13 条语料当场红 ✗，`TypeError: cannot create 'type' instances` ✓）。
    // 所以：**只有元类型自己**（self-typed ✓）被调用时才走 call 槽 ✓；其余**一切类**一律走**实例化** ✓。
    // **A-4 P4b-2**：容器 repr/str 的 CALL 期间"允许 worklist 挂起"守卫（任何返回都会清位）。
    // **A-4 P4**：`repr(obj)` 的用户脚本 `__repr__` ⇒ 挂起（仅外层字节码 CALL 直命中 repr）。
        // SAFETY: 类型身份刚确认 ⇒ `BuiltinFunctionObject` 载荷。
            // **A-4 P4b-2**：参数是内建容器（A-1 worklist 路径）⇒ 允许 worklist 在元素脚本
            // dunder 处挂起；真正挂起由 `container_repr` 消费这个置位。
                    // SAFETY: caller 是正在执行本次调用的帧，存活。
        // SAFETY: 槽位契约见 `CallFn`（借用视图 ＋ 新引用返回值）。
    // **`__call__`**（第 593 轮真缺口 ✓）：参照的调用协议里，**实例**只要有 `__call__` 就可调用 ✓
    // （先前 core 里**一处都没有** ✗ ⇒ 任何带 `__call__` 的用户类都报
    // `TypeError: 'X' object is not callable` ✗；`_sre.template` 要返回的**模板可调用对象**也压在这上面 ✓）。
    // 走**同一条属性通道** ✓（`attribute_lookup` ✓，与 `TS-44` 的其它方法一致 ✓）；`this` 就是 self ✓。
            // **`self_or_null` 那一格就是位置实参** ✓（第 625 轮真 bug 修 ✗）：装饰器应用编译成
            // `[装饰器, 被装饰对象] CALL 0` ✓（参照 `dis` 实测 ✓）⇒ 被装饰对象落在 `self_or_null` 槽 ✓，
            // 对"**非绑定**可调用"它就是**第一个位置实参** ✓。先前这一格在这条路上被**整格丢掉** ✗ ⇒
            // `@obj`（`obj` 带 `__call__`）报 `__call__() missing 1 required positional argument` ✓；
            // `functools.wraps` 返回的 `partial` 正是这么被套到 `reduce` 上的 ✓（实测它进 `__call__`
            // 时 `args＝()` ✗）。
                // **借用要变成实参表那份**（`P3-41` round 43 修 ✗）：`call_args` 是**转移**语义 ⇒
                // 直接塞借用指针会让被调方释放掉调用方那份 ⇒ 双重释放（实测 `import unittest` 崩：
                // `malloc(): unaligned tcache chunk detected`）。先 incref，调用方之后再还自己那份 ✓。
                // SAFETY: forwarded 由调用方保证存活。
            // **A-4 P2**：外层字节码 CALL 的目标就是这个可调用实例 ⇒ 内层 `__call__` 的脚本帧
            // 交给驱动；返回值就是 CALL 的结果（`CallCompletion::Result`）。
        // **`tp_call` 沿 MRO 继承** ✓（task-7）：上面只查了**精确类型**的 `call` 槽 ✗ ——
        // 参照的 `tp_call` 在**建子类时从基类继承** ✓（`class KeyedRef(weakref.ref)` 的实例照旧
        // 可调用 ✓）。动因：`Lib/importlib/_bootstrap.py` 的 `_WeakValueDictionary` 把嵌套
        // `KeyedRef` 放进 `data` 并在 `data[key]()` 里调用 ✓ —— 先前报
        // `TypeError: 'KeyedRef' object is not callable` ✗ ⇒ `importlib.import_module` 进
        // `_ModuleLock`（第二跳）就崩 ✗。
        // **只在"实例调用"这条路上找** ✓：类对象（含元类实例）走下面的实例化分派 ✓，
        // 且它们已在上面 `callable_type_ok` 判为 true ⇒ 到不了这里 ✓。
        // **`__call__` 优先** ✓：上面那条属性通道已先试过（`__call__` 在参照里就是"在更近的类上
        // 定义 tp_call 槽"的同义物 ✓），到这里说明整条 MRO 都没有 `__call__` ✓ ⇒ 才退到原生槽 ✓。
            // SAFETY: 槽位契约见 `CallFn`（借用视图 ＋ 新引用返回值）；`callable` 仍是原对象 ✓。
        // 实测：不可调用的对象被调用 ⇒ `TypeError: '<类型名>' object is not callable`
        // （此前报的是 VM 级的 `Unsupported`，属"没有实测口径就当没实现"；现在照参照报）
        // SAFETY: callable 是存活对象。
    // **类型对象被调用**（`list()`／`ValueError("x")`）：走类型自己的 `new` 槽（`OM-11`／`OM-14`），
    // 然后按 `OM-14` 找 `__init__`（Python 子类的覆写就落在那里）。
    // SAFETY: callable 是存活对象。
    // **`is_type_object` 才是对的判据** ✓（第 269 轮真 bug ✗）：先前要求"元类型**恰好是** `type`" ✗
    // ⇒ 元类型是 **Python 类**（`ABCMeta` 一族 ✓）的类被当成**不可调用** ✗（实测 `Lib/os.py` 的
    // `_Environ(...)` ⇒ `TypeError: 'ABCMeta' object is not callable` ✗）。一切**类对象**都该走实例化 ✓。
        // **`CALL` 的 `self` 槽：对"类调用"是第一个位置实参** ✓（第 279 轮真 bug 修 ✗）。
        // 参照的**装饰器**写法 `@property\ndef g(self): …` 产的是 `LOAD_NAME property; <函数>; CALL 0`
        // ✓ —— 那里**没有** `PUSH_NULL` ✓，函数落在 `self` 槽上 ✓，参照按 `property(g)` 解析 ✓
        //（实测 `dis` ✓）。先前这一支**丢掉** `bound_self` ✗ ⇒ `property(fget)` 的 `fget` 永远是 `None` ✗
        // ⇒ `@property` 描述的属性统统坏掉 ✗（与 `CHANGELOG` 里 `D.__new__(cls, a)` 报"缺 1 个实参"同源 ✓）。
            // 契约：`bound_self` 是**借用**（调用方持有）⇒ 为实参表新增一份 ✓
            // SAFETY: self_object 由调用方保证存活。
        // **A-4 P4**：`str(obj)` 的用户脚本 `__str__`（无则回退脚本 `__repr__`）⇒ 挂起；
        // 仅外层字节码 CALL 直命中内建 `str`、单实参、无关键字。
            // **A-4 P4b-2**：`str(容器)` 同样允许 A-1 worklist 在元素 dunder 处挂起。
                    // SAFETY: caller 是正在执行本次调用的帧，存活。
        // **A-4 P2：自定义元类 `__call__`**（参照：`C(...)` → `type(C).__call__(C, *args, **kw)`）。
        // 只在"外层字节码 CALL 直接命中本类"时派发（`outer_call_authorized`）：元类 `__call__`
        // 里再走 `super().__call__` 的嵌套实例化不会被再次劫走（避免自递归）。
            // SAFETY: callable 是存活对象。
        // SAFETY: class 由注册表持有。
        // SAFETY: 类型名由注册表持有，存活。
        // **`bool(x=10)` ⇒ TypeError** ✓（round 47；参照 `bool() takes no keyword arguments`）。
        // 本层 `NewFn` 契约里没有关键字一路 ⇒ 关键字会被静默丢掉 ✗（`test_bool.test_keyword_args`
        // 钉住）。先只收 `bool`（参照里 `float`／`list` 同款、`int`／`str` 是另一句 TypeError，
        // 那些留给后续轮按类型收口 —— 别在这里一刀切 ✗）。
        // **`list(...)` 一族的关键字**（round 110）：参照 `list() takes no keyword arguments` ✓
        //（`test_list.test_keyword_args`／`test_keywords_in_subclass` 钉住：普通子类同罪；
        // 子类若**自己**定义了 `__init__`／`__new__`，关键字归用户代码 ⇒ 不在这一档拒绝 ✓）。
        // **覆写优先、槽兜底**（第 605 轮真 bug 修 ✗）：参照的 `type.__call__` 只做
        // `cls.__new__(cls, *args)` ✓ —— 槽只是"C 层默认实现" ✓ ⇒ 有 Python 级 `__new__` 覆写时
        // **不能先调槽** ✗（否则 `class N(int)` 覆写 `__new__(cls, value, name)` 时槽先吃全部实参 ✓
        // ⇒ `int_new` 的 `base` 收到 `"three"` ✗，`Lib/re/_constants.py:70` 实测同型 ✓）。
        // **"我们自己挂的默认 `__new__`"按原生函数指针认** ✓（第 410 轮，task-21 G2 ✓）：
        // 先前只与 `type.__new__`／`object.__new__` 比**对象指针** ✗ ⇒ 给 `int/str/float/bytes/`
        // `list/dict/set` 挂上"自己的构造实现"后会被当成**用户覆写** ✗ ⇒ 先调它、再调一次
        // `__init__` ⇒ 语义错 ✓。现在统一交给 `is_default_new` ✓（那一处是"哪些是我们挂的"的
        // **一处真相** ✓）。
        // **类体里的 `__new__` 已被 `type.__new__` 包成 `staticmethod`** ✓（第 411 轮，task-22 ✓）：
        // 取值/分派都要**剥开**它 ✓（参照的 `cls.__new__` 属性访问也是剥开的 ✓；直接调用
        // `staticmethod` 对象则报 `'staticmethod' object is not callable` ✓ —— 别把包装体当可调用 ✗）。
                    // SAFETY: 类型身份刚确认 ⇒ `StaticMethodObject` 载荷；内层函数由它持有，存活。
        // SAFETY: 槽位由类型提供，契约见 `NewFn`。
            // `OM-11` 扩（裁决）：失败由**槽位**给原因，这里**直接透传**（不再由调用点猜
            // "cannot create '<类名>' instances" 那句话）
        // **`__new__` 分派**（`OM-14` 的"子类分派槽位"里 Python 侧那一半）。
        //
        // 实测口径：
        // - `__new__` 只可能在**类字典**里（`object` 不带默认 `__new__`，故查到的一定是覆写）
        // - 它拿到 `(cls, *args, **kwargs)`；返回值**不是**本类实例时 `__init__` **不**被调用
        //   （实测：`__new__` 返回 `42` 时 `B()` 就是 `42`）
        // - 返回值是本类（或子类）实例时照常调 `__init__`，且 `__init__` **仍拿到原实参**
        //
        // 所有权：`call_callable` 是**转移**语义（它消耗实参表），所以给 `__new__` 的那一份
        // 要自己新增；原引用留给 `__init__`，没走到 `__init__` 就归还。
        // **`type.__new__` 不算** ✗（第 190 轮真 bug 修复 ✓）：上面那行注释写的口径是
        // "`__new__` 只可能在**类字典**里" ✓，但自从 `type` 的命名空间里挂上 `__new__`（第 179 轮 ✓）
        // 之后，这里的查找会**翻到"元类型那一层"** ✗ ⇒ 于是**任何** `C()` 都变成
        // `type.__new__(C)` ✓（**1 个实参** ✗）⇒ 而 `type.__new__` 要 ≥3 个 ⇒ 报
        // "实际 0 个" 一类的怪错 ✓（实测：`import os` 就撞它 ✓）。
        // ⇒ 与第 179 轮元类那条同款处理 ✓：**是我们挂的那个就跳过** ✓，走默认实例化 ✓。
        // **`type.__new__` 与 `object.__new__` 都不算** ✗（第 193 轮补上后一半 ✓）：参照的实例化走的是
        // **类型自己的 `new` 槽** ✓（`list.__new__` 是**它自己**的 ✓，不是 `object.__new__` ✓）⇒
        // 这两个"我们自己挂的"默认实现只应作为**属性**存在 ✓（`@object.__new__` 那类用法 ✓），
        // **不参与**实例化分派 ✓；否则内建类型一被构造就撞"多给了实参" ✗（实测十多条语料当场变红 ✓）。
            // SAFETY: constructor 由类型字典持有；class 在注册表里；实参由调用方保证存活。
                // SAFETY: 同上。
                // SAFETY: 同上。
            // **构造器抛错 ⇒ 本次调用自己那份实参要还**（task-14 #f 同族真泄漏）：
            // `call_args`／`constructor_kwargs` 是给构造器的**新增**引用（转移给 `call_callable`
            // 由它按约归还 ✓），而**外层** `args`／`kwargs` 仍归本函数 ⇒ 先前 `?` 直接上抛，
            // 这两份没还 ⇒ 每失败一次漏一份（实测 `tuple(Plain())` ×2 千漏 2 千个 `Plain`：
            // `tuple_new_native` 不在 `is_default_new` 的名单里 ⇒ 走这条覆写支 ✓）。
            // SAFETY: created 是新引用，存活。
                    // SAFETY: initializer 由类型字典持有；created 是新引用；实参仍归本函数。
                    // 原实参与关键字实参转交给 `__init__`
                    // **`__init__` 抛错 ⇒ 本函数持有的 `created` 要还**（`init_args`／`kwargs`
                    // 已转移给 `call_callable`，由它按约归还 ✓；`created` 是构造函数交出的新引用，
                    // 先前 `?` 上抛时漏还 ⇒ 每失败一次漏一个实例）。
                    // **A-4 P2**：外层 CALL 直接命中本类时，`__init__` 的脚本帧交给驱动
                    // （`call_initializer` 内部置完成模式并校验返回值必须为 `None`）。
                    // 形参所有权（round 98 起默认）：帧已归还实参 ⇒ 不再补这一份（`PYAWA_FRAME_OWN=0` 才补）。
                    // 没有 `__init__`：把调用方那份实参归还
            // 没有覆写 ⇒ 上面槽已给出实例 ✓
        // **抽象类拦截**（round 64）：参照在 `object.__new__` 里就报 ✓。
        // `__init__`（`OM-14`：子类覆写要生效）。找到就"实例在先、实参在后"地调它。
        // **默认的 `object.__init__` 不算"有 `__init__`"**（第 310 轮）：它是本轮才挂上去的
        // （为了"在类型对象上取 dunder" ✓）⇒ 若不排除，`class C: pass` 的 `C(1)` 就会走"调
        // `__init__`"这条路 ⇒ **不再**报 `C() takes no arguments` ✗（`type_call` 那道测试当场变红 ✓）。
            // SAFETY: initializer 由类型字典持有，存活；这里新增一份引用交给调用。
            // SAFETY: created 是刚拿到的新引用；调用方那份由 `call_callable` 的返回交出，
            // 这里额外加一份给实参表。
            // **`__init__` 抛错 ⇒ 本函数持有的 `created` 要还**（同覆写支的口径：`call_args`／
            // `kwargs` 已转移给 `call_callable`，它按约归还；`created` 是槽位交出的新引用）。
            // **A-4 P2**：外层 CALL 直接命中本类时，`__init__` 的脚本帧交给驱动；
            // 其余情况照旧嵌套，返回值必须为 `None`（否则参照报 TypeError）。
            // 形参所有权（round 98 起默认）：帧已归还实参 ⇒ 不再补这一份（`PYAWA_FRAME_OWN=0` 才补）。
            // initializer 的那份引用由 `call_callable` 接手（它内部会按需释放）
            // 没有 `__init__`，且走的是**通用分配**（`attribute_new`）时，带实参创建就是错的
            // （实测 `Empty(1)` ⇒ `Empty() takes no arguments`）。
            //
            // 判据必须限定在通用分配上：内建类型（`ValueError('x')` 一类）的 `new` 槽是自己的
            // 实现、本来就能吃实参，不该被这条规则误伤。用**类型标志**而不是比较函数指针
            // （`rustc` 明说函数地址不保证唯一）。
            // SAFETY: class 由注册表持有。
            // **参照的实现规则**（第 229 轮修 ✗）：`X() takes no arguments` 只该在"`__new__` 是
            // `object.__new__`（没被覆盖）+ `__init__` 也没被覆盖"时出现 ✓；**覆盖了 `__new__`** 的
            // 类型（如 `module` ✓ —— 它的 `new` 槽是 `attribute_new` ✓）**允许**多余实参 ✓。
            // 先前一律按"通用分配"报错 ✗ ⇒ `types.ModuleType("x")` 报
            // `TypeError: module() takes no arguments` ✗（`Lib/` 里造模块对象的写法就断在这 ✓）。
            // **参照语义**（第 247 轮补 ✓）：`module("名字")` 走的是"覆盖了 `__new__`"这条路 ✓
            // ⇒ `object.__init__` 允许并忽略多余实参 ✓，但参照的 `module.__init__` 会**把名字记下** ✓
            //（实测 `types.ModuleType("x").__name__ == "x"` ✓）。这里补上这一步 ✓。
    // **先剥绑定方法**：剥出来的可能是函数（下面按"绑定位置参数"调），也可能是**原生**
    // （走原生分支、self 当 `bound` 递进去）。顺序很要紧——原生的
    // `BuiltinFunctionObject` 与 `FunctionObject` 布局不同，先当函数读会读到错位的内存
    // （症状是"misaligned pointer dereference"）。
    //
    // **可以嵌套多层**（task-18 实测 ✗）：`classmethod(A().foo)` 的 `__func__` 本身就是一个
    // **绑定方法**（`MethodObject` 里再套 `MethodObject`）；`B.bar()` 在参照里等价
    // `A().foo(B)` ✓。先前只剥**一层** ✗ ⇒ 剩下的仍是 `method` 对象却按 `FunctionObject`
    // 读载荷 ✗ ⇒ `function_defaults` 的 `to_vec` 读到垃圾长度 ⇒ `capacity overflow`／
    // misaligned panic（官方 `test_decorators` 的 `test_bound_function_inside_classmethod` ✓）。
    //
    // 剥法照参照的 `MethodType(f, x)(*a) == f(x, *a)` ✓：**每层方法对象的 `this`** 都是
    // "下一层的第一个位置实参"，**最内层**的 `this` 才是真正的绑定 self ✓。
    // **调用方交来的 `bound_self` 在 callable 是方法对象时按旧口径丢弃** ✓ —— 那是内部调用点
    // （`iter_value` 的 `__iter__`、`call_dunder_method` 一族）给"**未绑定**函数"准备的 self；
    // 方法对象自带 `this` ✓，再塞一份会把 receiver 重复传进去 ✗（实测 `range` 迭代当场
    // `TypeError: range indices must be integers or slices, not range` ✗）。
    // SAFETY: callable 是存活对象。
        // SAFETY: 类型身份刚确认 ⇒ 载荷是 `MethodObject`；函数与实例都由它持有、存活
        //（方法对象各持一份引用 ⇒ 整条链在调用期间都活着 ✓）。
            // 上一层方法对象的 `this` ⇒ 本层调用的**第一个位置实参** ✓（上面那条 `MethodType` 等式）。
            // 实参表按"转移语义"被下面的调用路径消费 ⇒ 这里先新增一份 ✓。
            // SAFETY: previous_layer 由上一层方法对象持有、存活。
    // 单层方法 ⇒ 最内层 `this` 就是它自己的绑定 self（与旧口径一致 ✓）；没有方法层 ⇒ 用调用方的。
    // **原生可调用对象**（`AB-24`：宿主函数与内建函数的落点）：实参以**借用视图**递进去，
    // 返回值是**新引用**。绑定方法形态在这里剥掉绑定并当第一个位置实参。
    // SAFETY: callable 是存活对象。
        // SAFETY: 类型身份已确认。
        // **未绑定方法描述符**（round 151）：从**类型对象**上取内建方法（`list.__len__`）时，
        // 名字带 `descriptor:` 前缀 ⇒ 把**第一个位置实参**当 `self` ✓（参照的 method_descriptor ✓）。
        // 用名字前缀而不是加结构字段：`BuiltinFunctionObject::new` 由 `py_object!` 按字段生成，
        // 加字段要改 20+ 个调用点且动布局尺寸 ✓ —— 前缀是零成本约定（名字只在 repr 用 ✓）。
        // SAFETY: 签名契约见 `NativeFn`（借用视图 ＋ 新引用返回值）。
        // 借用视图：实参的引用仍归本函数，调用完要按约归还
        // `bound` 是**借用**：不在这里释放（调用方持有；契约见本函数开头）
    // **W6-2**：直接借用函数载荷的 defaults/kwdefaults，不再每次 clone 一个 Vec。
    // SAFETY: 上面的类型分派已确认进入函数路径，callable 存活到本次调用结束。
    // **`__globals__`**：函数帧的全局映射取自函数自己（`BC-57`）；`MAKE_FUNCTION` 时捕获。
        // SAFETY: callable 是存活对象。
            // SAFETY: 类型身份已确认。
    // SAFETY: 函数持有一份对 code object 的引用，故它在函数存活期间有效。
    // **B Phase3**：极简函数／方法体内联（属性读写、全局 `g = g + 1; return g`），不建 Frame。
        // 契约：`bound_self` 是**借用**（调用方持有那份引用）；实参表由 `bind_arguments` 接手，
        // 故这里先为它新增一份。
        // SAFETY: self_object 由调用方保证存活。
    // **B Phase3**：精确位置实参、无默认／无 varargs／无 kwargs／无 kwonly ⇒ 直填 locals，跳过 bind 全表。
    // **帧类型是"内部"类型** ✓（不进探测表 ✓）⇒ 这里必须用 `type_named` ✗（用 `builtin_type` 会 panic ✓）。
        // 帧接手的是**新引用**（`Frame::clear` 会释放它）
        // SAFETY: 映射由函数持有，存活。
    // **建帧装闭包**（`CPython` 3.11+ 的时机）：第 i 个自由槽 ← 闭包元组第 i 项（cell 对象）
    // **整条闭包一次装完** ✓（第 637 轮真 bug 修 ✗）：先前是**逐条**调 `install_closure(&[cell])` ✗
    // —— 而 `install_closure` 自己会从**第一个** `Free` 槽开始按序装 ✓ ⇒ 每一次调用**都装到槽 0** ✗
    // ⇒ 第二个及之后的自由变量**永远拿到空 cell** ✓（实测 `def c(first, second=2): def inner():
    // return first + second` ⇒ 读 `second` 报 "free variable … 还没有值" ✗；`functools.lru_cache` 的
    // `decorating_function`（闭包 `maxsize`／`typed` ✓）同型 ✓ —— `import re` 就断在这 ✓）。
        // SAFETY: cell 由函数的闭包持有，存活；帧要自己那份引用。
    // SAFETY: 上面每条各新增一份引用，由 `install_closure` 接手 ✓。
    // **生成器／协程函数**（`CO_GENERATOR` ＝ 32、`CO_COROUTINE` ＝ 128，都实测过）：
    // `CALL` **不**跑函数体，而是把挂起的帧包成对应的对象交出去
    // （实测骨架：函数体第一条是 `RETURN_GENERATOR`，恢复时才从 `POP_TOP` 继续）。
    // 两者的载荷同形（一个挂起的帧 ＋ 标志），只是类型不同：`repr` 的词、以及协程**不是迭代器**。
    // **判定顺序**（round 219）：异步生成器（0x200）／协程（0x80）先于普通生成器（0x20）——
    // async 体的合成 `yield` 也会带 `0x20` 吗？规范上不带（参照 flags 0x203／0x83 ✓）；
    // 本层编译器已按 `is_async` 清掉 `0x20`，这里保持"先特例后普通"更稳 ✓。
        // 生成器要**自己持有一份帧的引用**（`GeneratorObject` 的 traverse／clear 会释放它）——
        // 漏了这一份，`call_callable` 一返回帧就被释放，生成器拿到的是悬垂指针。
        // SAFETY: frame 由本函数持有，这里新增一份引用交给生成器。
        // **`f_generator` 反向引用**（round 83／round 315）：**借用**，不新增引用。
        // 生成器→帧是强引用；帧→生成器若也强引用就成环，生成器被丢弃后帧/局部变量
        // 要等 GC 才清（refcount 探针 +1）。`generator_clear` 会在释放帧前清这里。
    // **调用深度记账**（第 319 轮）：本层的"调用"就是这里的 **Rust 递归** ✗ ⇒ 不设限的话
    // Python 层的深递归会顶穿**原生栈**（对拍测试线程的栈更小 ⇒ 那族 `-11` × 29 就是这么来的 ✓）。
    // 记账点选在**真正要跑函数体**之前 ✓（生成器那条**不算深度**：它只是把挂起的帧交出去 ✓）；
    // 出错路径与正常路径都要配对 `leave_call` ✓。
    // **S2（P0 起按帧）＋ A-4 P0 挂起内核**：只有**当前正在执行的帧**才是授权来源。
    //
    // 顺序很重要：先看挂起内核（opcode 需要这一次用户调用），再看字节码 CALL 的延迟目标
    // （S2 让 CALL 指令整体完成）。两者都由驱动 `execute_stack` 消费，且都**不新开原生 execute**。
        // SAFETY: `current_frame` 是正在执行本调用的帧（本调用发生在它的指令内），帧存活；
        // 帧类型由 CurrentFrameGuard 的安装点保证。
                // 重放：这个脚本调用上次已经跑过 ⇒ 直接用上次的结果（不再执行）。
                // `frame` 由本函数拥有；return 时归还它那份引用（等价于"没跑函数体"）。
            // 第一次遇到本次用户调用 ⇒ 把准备好的帧交回驱动；父帧操作数仍在值栈上。
        // **A-4 P2**：`CALL` 的"内层脚本调用"完成模式（类实例化 `__init__`／实例 `__call__`）。
        // 只由本文件在**内层调用之前**一次性置位；消费后子帧返回值按模式完成 CALL。
            // **转移**这份帧引用给驱动（`Owned` 的 Drop 会释放；这里刻意不让它跑）。
            // **转移**这份帧引用给驱动（`Owned` 的 Drop 会释放；这里刻意不让它跑）。
        // SAFETY: frame 刚分配，存活；code 名用于过滤。
    // JIT 自调用 ABI：当前函数对象在函数体执行期间可见；保留一份引用防被调用者提前释放。
    // SAFETY: held_function 是本次 retain 的引用；当前帧已返回。
        // SAFETY: frame 仍由本函数持有。
            // **逐帧展开回溯链**（round 84）：参照里异常穿过**每一个 Python 帧**都会往
            // `__traceback__` 链上补一条（`tb_frame` = 该帧、`tb_next` = 内层那条）✓；
            // 先前只有 `raise()` 在抛出帧挂一条 ✗ ⇒ `tb_next` 只剩 1 帧 ✗（`test_frame` 的
            // `make_frames` 沿 tb_next 走不到 outer/inner ⇒ 多格红 ✓）。
            // 时机：`execute` 返回时 `CurrentFrameGuard` 已把 `current_frame` 还原成**调用者**
            // ⇒ 这条 tb 的 `tb_frame` 正是调用者、行号停在 CALL 位置 ✓。
        // SAFETY: frame 仍由本函数持有（即将 drop）。
    // **显式落域**（round 196 诊断）：正常作用域结束也该落域；显式 `drop` 便于确认。
