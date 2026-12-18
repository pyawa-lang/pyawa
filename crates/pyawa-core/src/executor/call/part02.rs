use super::*;
pub(crate) fn call_callable(
    instance: &Instance,
    callable: NonNull<Header>,
    bound_self: Option<NonNull<Header>>,
    args: Vec<NonNull<Header>>,
    kwargs: Vec<(NonNull<Header>, NonNull<Header>)>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    let ty = unsafe { callable.as_ref() }.ty();
    if args.len() == 1
        && kwargs.is_empty()
        && bound_self.is_none()
        && ty == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_fn 已登记")
    {
        let builtin = unsafe { &*callable.as_ptr().cast::<crate::BuiltinFunctionObject>() };
        if builtin.name() == "len" {
            let argument = args[0];
            let argument_type = instance.type_of(argument);
            let exact = [
                HotId::List, HotId::Tuple, HotId::Dict, HotId::Str,
                HotId::Bytes, HotId::ByteArray, HotId::Range,
            ]
            .into_iter()
            .any(|id| instance.hot_type_is(id, argument_type));
            if exact {
                if let Some(length) = instance.length_of(argument) {
                    let result = instance.new_int(length as i64);
                    for argument in args {
                        unsafe { instance.release_object(argument.as_ptr()) };
                    }
                    for (key, value) in kwargs {
                        unsafe {
                            instance.release_object(key.as_ptr());
                            instance.release_object(value.as_ptr());
                        }
                    }
                    return Ok(result);
                }
            }
        }
    }
    let callable_is_metatype = instance.is_type_object(callable)
        && unsafe { callable.as_ref() }.ty().as_ptr() == callable.as_ptr().cast::<TypeObject>();
    let call_slot = if instance.is_type_object(callable) && !callable_is_metatype {
        None
    } else {
        unsafe { ty.as_ref() }.slots().call
    };
    let mut _repr_arm: Option<ReprArmGuard<'_>> = None;
    if !callable_is_metatype
        && unsafe { callable.as_ref() }.ty()
            == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_fn 已登记")
        && args.len() == 1
        && kwargs.is_empty()
        && outer_call_authorized(instance, callable)
    {
        let builtin = unsafe { &*callable.as_ptr().cast::<crate::builtin_objects::BuiltinFunctionObject>() };
        if builtin.name() == "repr" {
            if let Some((dunder, this, dunder_name)) =
                text_dunder(instance, args[0], "__repr__")
            {
                return suspend_text_call(
                    instance, dunder, this, dunder_name, "__repr__", args, kwargs, opcode,
                );
            }
            if crate::builtin_objects::repr_worklist::inline_kind(instance, args[0]).is_some() {
                if let Some(caller) = instance.current_frame() {
                    let frame = unsafe { &*caller.as_ptr().cast::<Frame>() };
                    frame.set_native_plan_armed(true);
                    _repr_arm = Some(ReprArmGuard { frame });
                }
            }
        }
    }
    if let Some(slot) = call_slot {
        let result = unsafe { slot(callable.as_ptr(), bound_self, &args, &kwargs, instance) };
        for argument in args {
            release(instance, argument);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        return result;
    }

    let callable_type_ok = ty == instance.hot_type(HotId::Function).expect("function 已登记")
        || instance.is_type_object(callable)
        || ty == instance.hot_type(HotId::Method).expect("method 已登记")
        || ty == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记");
    if !callable_type_ok {
        if let Some(found) = attribute_lookup_swallowing(instance, callable, "__call__") {
            let (function, this) = match found {
                Attribute::Method { function, this } => (function, this),
                Attribute::Value(method) | Attribute::Owned(method) => (method, callable),
            };
            let mut call_args = args;
            if let Some(forwarded) = bound_self {
                unsafe { instance.incref_object(forwarded.as_ptr()) };
                call_args.insert(0, forwarded);
            }
            let _completion = if outer_call_authorized(instance, callable) {
                CallCompletionGuard::install(instance, FrameCallCompletion::Result)
            } else {
                None
            };
            return call_callable(instance, function, Some(this), call_args, kwargs, opcode);
        }
        if let Some(slot) = inherited_call_slot(ty) {
            let result = unsafe { slot(callable.as_ptr(), bound_self, &args, &kwargs, instance) };
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            return result;
        }
    }
    if !callable_type_ok {
        for value in args {
            release(instance, value);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        let name = instance.type_name(unsafe { callable.as_ref() }.ty());
        return Err(raise_builtin(
            instance,
            "TypeError",
            &format!("'{name}' object is not callable"),
        ));
    }

    if instance.is_type_object(callable) {
        let mut args = args;
        if let Some(self_object) = bound_self {
            unsafe { instance.incref_object(self_object.as_ptr()) };
            args.insert(0, self_object);
        }
        let class = callable.cast::<TypeObject>();
        if bound_self.is_none()
            && class == instance.singletons().str_type()
            && args.len() == 1
            && kwargs.is_empty()
            && outer_call_authorized(instance, callable)
            && instance.type_of(args[0]) != instance.singletons().str_type()
        {
            if let Some((dunder, this, dunder_name)) =
                text_dunder(instance, args[0], "__str__")
            {
                return suspend_text_call(
                    instance, dunder, this, dunder_name, "__str__", args, kwargs, opcode,
                );
            }
            if crate::builtin_objects::repr_worklist::inline_kind(instance, args[0]).is_some() {
                if let Some(caller) = instance.current_frame() {
                    let frame = unsafe { &*caller.as_ptr().cast::<Frame>() };
                    frame.set_native_plan_armed(true);
                    _repr_arm = Some(ReprArmGuard { frame });
                }
            }
        }
        if outer_call_authorized(instance, callable) {
            let metaclass = unsafe { callable.as_ref() }.ty();
            let custom_meta_call = instance
                .type_lookup_owner(metaclass, "__call__")
                .is_some_and(|(owner, _)| Some(owner) != instance.hot_type(HotId::Type));
            if custom_meta_call {
                if let Some(found) = attribute_lookup_swallowing(instance, callable, "__call__") {
                    let (function, this) = match found {
                        Attribute::Method { function, this } => (function, this),
                        Attribute::Value(method) | Attribute::Owned(method) => (method, callable),
                    };
                    let _completion = CallCompletionGuard::install(
                        instance,
                        FrameCallCompletion::Result,
                    );
                    return call_callable(instance, function, Some(this), args, kwargs, opcode);
                }
            }
        }
        let new_slot = unsafe { class.as_ref() }.slots().new;
        let class_name = unsafe { class.as_ref() }.name().to_owned();
        let Some(new_slot) = new_slot else {
            let message = format!("cannot create '{class_name}' instances");
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            return Err(raise_builtin(instance, "TypeError", &message));
        };
        let list_like = instance.hot_type(HotId::List)
            .is_some_and(|list_type| instance.is_subtype(class, list_type));
        let user_constructor = instance
            .type_lookup_owner(class, "__init__")
            .map(|(owner, _)| {
                Some(owner) != instance.hot_type(HotId::Object)
                    && Some(owner) != instance.hot_type(HotId::List)
            })
            .unwrap_or(false)
            || instance
                .type_lookup_owner(class, "__new__")
                .map(|(owner, _)| {
                    Some(owner) != instance.hot_type(HotId::Object)
                        && Some(owner) != instance.hot_type(HotId::List)
                })
                .unwrap_or(false);
        if list_like && !kwargs.is_empty() && !user_constructor {
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            return Err(raise_builtin(
                instance,
                "TypeError",
                "list() takes no keyword arguments",
            ));
        }
        if class_name == "bool" && !kwargs.is_empty() {
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            return Err(raise_builtin(
                instance,
                "TypeError",
                "bool() takes no keyword arguments",
            ));
        }
        let override_new = instance
            .type_lookup(class, "__new__")
            .map(|found| {
                if instance.type_name(instance.type_of(found)) == "staticmethod" {
                    unsafe { &*found.as_ptr().cast::<crate::builtin_objects::StaticMethodObject>() }
                        .function()
                } else {
                    found
                }
            })
            .filter(|found| !crate::builtin_objects::is_default_new(instance, *found));
        let created_from_slot: Option<NonNull<Header>> = if override_new.is_none() {
            Some(match unsafe { new_slot(class, &args, instance) } {
            Ok(created) => created,
            Err(error) => {
                for argument in args {
                    release(instance, argument);
                }
                for (key, value) in kwargs {
                    release(instance, key);
                    release(instance, value);
                }
                return Err(error);
            }
            })
        } else {
            None
        };
        let created = if let Some(constructor) = override_new {
            let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
            unsafe {
                instance.incref_object(constructor.as_ptr());
                instance.incref_object(class.cast::<Header>().as_ptr());
            }
            call_args.push(class.cast::<Header>());
            for argument in args.iter().copied() {
                unsafe { instance.incref_object(argument.as_ptr()) };
                call_args.push(argument);
            }
            let mut constructor_kwargs: Vec<(NonNull<Header>, NonNull<Header>)> =
                Vec::with_capacity(kwargs.len());
            for (key, value) in kwargs.iter().copied() {
                unsafe {
                    instance.incref_object(key.as_ptr());
                    instance.incref_object(value.as_ptr());
                }
                constructor_kwargs.push((key, value));
            }
            let created = match call_callable(
                instance,
                constructor,
                None,
                call_args,
                constructor_kwargs,
                opcode,
            ) {
                Ok(created) => created,
                Err(error) => {
                    for argument in args.iter().copied() {
                        release(instance, argument);
                    }
                    for (key, value) in kwargs.iter().copied() {
                        release(instance, key);
                        release(instance, value);
                    }
                    return Err(error);
                }
            };
            let is_instance = instance.is_subtype(unsafe { created.as_ref() }.ty(), class);
            if is_instance {
                if let Err(error) = reject_abstract_instantiation(instance, class, &class_name) {
                    release(instance, created);
                    for argument in args.iter().copied() {
                        release(instance, argument);
                    }
                    for (key, value) in kwargs.iter().copied() {
                        release(instance, key);
                        release(instance, value);
                    }
                    return Err(error);
                }
            }
            let initializer = if is_instance {
                instance.type_lookup(class, "__init__")
            } else {
                None
            };
            match initializer {
                Some(initializer) => {
                    let mut init_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
                    unsafe {
                        instance.incref_object(initializer.as_ptr());
                        instance.incref_object(created.as_ptr());
                    }
                    init_args.push(created);
                    init_args.extend(args.iter().copied());
                    if let Err(error) = call_initializer(
                        instance,
                        class,
                        created,
                        initializer,
                        init_args,
                        kwargs,
                        opcode,
                    ) {
                        release(instance, created);
                        return Err(error);
                    }
                    if !crate::instance::frame_own_params() {
                        let own_finalizer = instance
                            .type_lookup_owner(class, "__del__")
                            .is_some_and(|(owner, _)| owner == class);
                        if instance.type_name(instance.type_of(initializer)) == "function"
                            && !own_finalizer
                        {
                            release(instance, created);
                        }
                    }
                }
                None => {
                    for argument in args.iter().copied() {
                        release(instance, argument);
                    }
                    for (key, value) in kwargs.iter().copied() {
                        release(instance, key);
                        release(instance, value);
                    }
                }
            }
            return Ok(created);
        } else {
            created_from_slot.expect("槽路径已给出实例")
        };

        if let Err(error) = reject_abstract_instantiation(instance, class, &class_name) {
            release(instance, created);
            for argument in args.iter().copied() {
                release(instance, argument);
            }
            for (key, value) in kwargs.iter().copied() {
                release(instance, key);
                release(instance, value);
            }
            return Err(error);
        }

        let default_init = instance.hot_type(HotId::Object)
            .and_then(|object| instance.type_lookup(object, "__init__"));
        let initializer = instance
            .type_lookup(class, "__init__")
            .filter(|found| Some(*found) != default_init);
        if let Some(initializer) = initializer {
            let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
            unsafe { instance.incref_object(initializer.as_ptr()) };
            unsafe { instance.incref_object(created.as_ptr()) };
            call_args.push(created);
            call_args.extend(args.iter().copied());
            if let Err(error) = call_initializer(
                instance,
                class,
                created,
                initializer,
                call_args,
                kwargs,
                opcode,
            ) {
                release(instance, created);
                return Err(error);
            }
            if !crate::instance::frame_own_params() {
                let own_finalizer = instance
                    .type_lookup_owner(class, "__del__")
                    .is_some_and(|(owner, _)| owner == class);
                let is_function_initializer =
                    instance.type_name(instance.type_of(initializer)) == "function";
                if is_function_initializer && !own_finalizer {
                    release(instance, created);
                }
            }
        } else {
            let generic_allocation = unsafe { class.as_ref() }.has_generic_allocation();
            let overrides_new = instance.hot_type(HotId::Module)
                .map(|module_type| module_type.cast::<crate::TypeObject>() == class)
                .unwrap_or(false);
            if overrides_new && !args.is_empty() {
                if let Some(name) = instance.text_of(args[0]).map(|text| text.to_owned()) {
                    let value = instance.new_str(&name);
                    crate::executor::runtime::discard_exec_result(
                        instance,
                        crate::executor::protocol::instance_attribute_set(
                            instance,
                            created,
                            "__name__",
                            value,
                            0,
                        ),
                    );
                }
            }
            let exception_subclass = instance.hot_type(HotId::BaseException)
                .is_some_and(|base| instance.is_subtype(class, base));
            if generic_allocation
                && !overrides_new
                && !exception_subclass
                && (!args.is_empty() || !kwargs.is_empty())
            {
                for argument in args {
                    release(instance, argument);
                }
                for (key, value) in kwargs {
                    release(instance, key);
                    release(instance, value);
                }
                release(instance, created);
                let message = format!("{class_name}() takes no arguments");
                return Err(raise_builtin(instance, "TypeError", &message));
            }
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
        }
        return Ok(created);
    }

    let method_type = instance.hot_type(HotId::Method).expect("method 已登记");
    let caller_bound_self = bound_self;
    let mut callable = callable;
    let mut args = args;
    let mut layer_self: Option<NonNull<Header>> = None;
    while unsafe { callable.as_ref() }.ty() == method_type {
        let method = unsafe { &*callable.as_ptr().cast::<MethodObject>() };
        let inner = method.function();
        let this = method.this();
        if let Some(previous_layer) = layer_self {
            unsafe { instance.incref_object(previous_layer.as_ptr()) };
            args.insert(0, previous_layer);
        }
        layer_self = Some(this);
        callable = inner;
    }
    let bound_self = match layer_self {
        Some(innermost) => Some(innermost),
        None => caller_bound_self,
    };

    if unsafe { callable.as_ref() }.ty() == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记") {
        let native = unsafe { &*callable.as_ptr().cast::<BuiltinFunctionObject>() };
        let function = native.function();
        let descriptor = native.name().starts_with("descriptor:");
        let (bound, forwarded) = if descriptor && bound_self.is_none() && !args.is_empty() {
            (Some(args[0]), &args[1..])
        } else {
            let bound = match bound_self {
                Some(self_object) => Some(self_object),
                None => None,
            };
            (bound, &args[..])
        };
        let result = unsafe { function(instance, bound, forwarded, &kwargs) };
        for argument in args {
            release(instance, argument);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        return result;
    }

    let function_object = unsafe { &*callable.as_ptr().cast::<FunctionObject>() };
    let code_header = function_object.code();
    let defaults = function_object.defaults();
    let kwdefaults = function_object.kwdefaults();
    let function_globals = {
        let is_function = unsafe { callable.as_ref() }.ty() == instance.hot_type(HotId::Function).expect("function 已登记");
        if is_function {
            unsafe { &*callable.as_ptr().cast::<FunctionObject>() }.globals()
        } else {
            None
        }
    };
    let code = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };

    if kwargs.is_empty()
        && defaults.is_empty()
        && kwdefaults.is_none()
        && function_object.closure_slice().is_empty()
        && code.flags() & 0x2a0 == 0
    {
        if let Some(result) = try_inline_attr_method(instance, code, bound_self, &args) {
            for argument in args {
                release(instance, argument);
            }
            return result;
        }
        if let Some(result) =
            try_inline_global_add1(instance, code, function_globals, bound_self, &args)
        {
            for argument in args {
                release(instance, argument);
            }
            return result;
        }
    }

    if let Some(self_object) = bound_self {
        unsafe { instance.incref_object(self_object.as_ptr()) };
        args.insert(0, self_object);
    }

    let mut locals = code.take_frame_locals(code.nlocals());
    let exact_positional = kwargs.is_empty()
        && defaults.is_empty()
        && kwdefaults.is_none()
        && !code.has_varargs()
        && !code.has_varkeywords()
        && code.kwonlyargcount() == 0
        && args.len() == code.argcount()
        && code.nlocals() >= code.argcount();
    if exact_positional {
        for (index, value) in args.into_iter().enumerate() {
            locals[index] = Some(value);
        }
    } else {
        bind_arguments(instance, code, args, kwargs, &defaults, kwdefaults, opcode, &mut locals)?;
    }

    let frame_type = instance.hot_type(HotId::Frame)
        .expect("引导期已登记 frame 类型（内部类型 ✓）");
    let frame = instance.alloc_frame(Frame::for_code_with_locals(
        frame_type,
        &own_code(instance, code_header),
        locals,
    ));
    if let Some(mapping) = function_globals {
        unsafe { instance.incref_object(mapping.as_ptr()) };
        frame.get().set_globals(mapping);
    }

    let closure = function_object.closure_slice();
    for cell in closure.iter() {
        unsafe { instance.incref_object(cell.as_ptr()) };
    }
    let _ = frame.get().install_closure(&closure);

    let wrapped_type = if code.flags() & 0x200 != 0 {
        Some("async_generator")
    } else if code.flags() & 0x80 != 0 {
        Some("coroutine")
    } else if code.flags() & 0x20 != 0 {
        Some("generator")
    } else {
        None
    };
    if let Some(type_name) = wrapped_type {
        frame.get().suspend()?;
        unsafe { instance.incref_object(frame.as_ptr().cast::<Header>().as_ptr()) };
        let generator = instance.alloc(GeneratorObject::new(
            builtin_type(instance, type_name),
            frame.as_ptr().cast::<Header>(),
            Cell::new(false),
            Cell::new(false),
            Cell::new(false),
        ));
        let generator_header = generator.as_ptr().cast::<Header>();
        frame.get().set_generator_borrowed(Some(generator_header));
        return Ok(generator.into_raw().cast::<Header>());
    }

    if instance.enter_call().is_err() {
        return Err(instance.raise_builtin_error(
            "RecursionError",
            "maximum recursion depth exceeded",
        ));
    }
    if let Some(caller_header) = instance.current_frame() {
        let caller = unsafe { &*caller_header.as_ptr().cast::<Frame>() };
        if caller.suspension_armed() {
            if let Some(value) = caller.suspension_memo_hit(instance) {
                instance.leave_call();
                return Ok(value);
            }
            caller.arm_suspension(false);
            let raw = frame.as_ptr().cast::<Header>();
            core::mem::forget(frame);
            return Err(ExecError::SuspendScriptCall { frame: raw });
        }
        if let Some(mode) = caller.take_call_completion() {
            let mut result_override = None;
            let mut next_default = None;
            let mut text_label = None;
            let mut native_child = false;
            match mode {
                FrameCallCompletion::Result => {}
                FrameCallCompletion::Override(value) => result_override = Some(value),
                FrameCallCompletion::NextDefault(value) => next_default = Some(value),
                FrameCallCompletion::Text(label) => text_label = Some(label),
                FrameCallCompletion::NativeChild => native_child = true,
            }
            instance.set_pending_function(Some(callable));
            let raw = frame.as_ptr().cast::<Header>();
            core::mem::forget(frame);
            return Err(ExecError::DeferredScriptCall {
                frame: raw,
                result_override,
                next_default,
                text_label,
                native_child,
            });
        }
        if caller.deferred_target() == Some(callable) {
            caller.set_deferred_target(None);
            instance.set_pending_function(Some(callable));
            let raw = frame.as_ptr().cast::<Header>();
            core::mem::forget(frame);
            return Err(ExecError::DeferredScriptCall {
                frame: raw,
                result_override: None,
                next_default: None,
                text_label: None,
                native_child: false,
            });
        }
    }
    static FRAME_DROP_DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let frame_debug = crate::diag::flag_cached("PYAWA_FRAME_DROP_DEBUG", &FRAME_DROP_DEBUG);
    if frame_debug {
        let name = unsafe { &*code_header.as_ptr().cast::<crate::CodeObject>() }
            .name()
            .to_owned();
        eprintln!(
            "[frame-drop] begin code={name} ptr={:p} rc={}",
            frame.as_ptr(),
            frame.get().header.refcount()
        );
    }
    let previous_function = instance.current_function();
    let held_function = instance.retain(callable);
    instance.set_current_function(Some(held_function));
    let self_runner = instance.take_jit_self_runner();
    let outcome = if let Some(runner) = self_runner {
        match execute_with_jit_runner(instance, &frame, runner) {
            Ok(Some(value)) => Ok(ExecOutcome::Returned(value)),
            Ok(None) => execute(instance, &frame),
            Err(error) => Err(error),
        }
    } else {
        execute(instance, &frame)
    };
    instance.set_current_function(previous_function);
    unsafe { instance.release_object(held_function.as_ptr()) };
    instance.leave_call();
    if frame_debug {
        let name = unsafe { &*code_header.as_ptr().cast::<crate::CodeObject>() }
            .name()
            .to_owned();
        eprintln!(
            "[frame-drop] end code={name} ptr={:p} rc={}",
            frame.as_ptr(),
            frame.get().header.refcount()
        );
    }
    let frame_rc_before_return = frame.get().header.refcount();
    let result = match outcome {
        Ok(ExecOutcome::Returned(value)) => Ok(value_into_raw(instance, value)),
        Ok(ExecOutcome::Yielded(_)) => Err(ExecError::Unsupported {
            opcode,
            what: "非生成器函数不该让出（码元被改坏了？）",
        }),
        Err(ExecError::Raised { exception }) => {
            crate::executor::runtime::attach_traceback(instance, exception.get());
            Err(ExecError::Raised { exception })
        }
        Err(other) => Err(other),
    };
    if frame_debug {
        eprintln!(
            "[frame-drop] before-drop ptr={:p} rc={frame_rc_before_return}",
            frame.as_ptr()
        );
    }
    drop(frame);
    result
}

