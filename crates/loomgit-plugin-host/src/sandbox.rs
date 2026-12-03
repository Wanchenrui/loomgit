use serde_json::Value;
use wasm_instrument::{
    gas_metering::{self, host_function, ConstantCostRules},
    parity_wasm::elements as w,
};
use wasmi::{
    Externals, FuncInstance, FuncRef, ImportsBuilder, Module, ModuleImportResolver, ModuleInstance,
    RuntimeArgs, RuntimeValue, Signature, Trap, TrapCode, ValueType,
};

pub(crate) const MEMORY: usize = 16 * 1024 * 1024;
const PAGES: u32 = MEMORY as u32 / 65536;
const MAX_IO: usize = MEMORY / 4;

struct Meter {
    fuel: u64,
    fault: Option<&'static str>,
}

impl ModuleImportResolver for Meter {
    fn resolve_func(&self, field: &str, sig: &Signature) -> Result<FuncRef, wasmi::Error> {
        if field != "fuel" || sig.params() != [ValueType::I64] || sig.return_type().is_some() {
            return Err(wasmi::Error::Instantiation("invalid meter import".into()));
        }
        Ok(FuncInstance::alloc_host(sig.clone(), 0))
    }
}

impl Externals for Meter {
    fn invoke_index(&mut self, _: usize, args: RuntimeArgs) -> Result<Option<RuntimeValue>, Trap> {
        let cost: i64 = args.nth_checked(0)?;
        if cost < 0 {
            self.fault = Some("memory growth denied");
        } else if let Some(fuel) = self.fuel.checked_sub(cost as u64) {
            self.fuel = fuel;
            return Ok(None);
        } else {
            self.fault = Some("instruction fuel exhausted");
        }
        Err(TrapCode::Unreachable.into())
    }
}

pub(crate) struct Sandbox(Module);

fn limit_growth(module: &mut w::Module) -> Result<(), String> {
    use w::Instruction::*;
    let types = module.type_section().map(|s| s.types()).unwrap_or_default();
    let params: Vec<_> = module
        .function_section()
        .map(|s| s.entries())
        .unwrap_or_default()
        .iter()
        .map(|function| {
            let w::Type::Function(ty) = &types[function.type_ref() as usize];
            ty.params().len() as u32
        })
        .collect();
    if let Some(code) = module.code_section_mut() {
        for (body, n) in code.bodies_mut().iter_mut().zip(params) {
            if !body
                .code()
                .elements()
                .iter()
                .any(|op| matches!(op, GrowMemory(_)))
            {
                continue;
            }
            let scratch = body
                .locals()
                .iter()
                .try_fold(n, |sum, l| sum.checked_add(l.count()))
                .ok_or("local limit")?;
            body.locals_mut().push(w::Local::new(1, w::ValueType::I32));
            let ops = body.code_mut().elements_mut();
            let old = std::mem::take(ops);
            for op in old {
                let grows = matches!(op, GrowMemory(_));
                ops.push(op);
                if grows {
                    // The cap is enforced by wasmi. Turn its memory.grow failure value
                    // into a distinct host fault, including for guests that discard it.
                    ops.extend([
                        TeeLocal(scratch),
                        I32Const(-1),
                        I32Eq,
                        If(w::BlockType::NoResult),
                        I64Const(-1),
                        Call(0),
                        Unreachable,
                        End,
                        GetLocal(scratch),
                    ]);
                }
            }
        }
    }
    Ok(())
}

impl Sandbox {
    pub fn compile(bytes: &[u8]) -> Result<Self, String> {
        let mut module = w::deserialize_buffer::<w::Module>(bytes).map_err(|e| e.to_string())?;
        if module
            .import_section()
            .is_some_and(|s| !s.entries().is_empty())
        {
            return Err("沙箱拒绝外部导入。".into());
        }
        if let Some(mem) = module.memory_section_mut() {
            for entry in mem.entries_mut() {
                let lim = entry.limits();
                let max = lim.maximum().unwrap_or(PAGES).min(PAGES);
                if lim.initial() > max {
                    return Err("memory growth denied".into());
                }
                *entry = w::MemoryType::new(lim.initial(), Some(max));
            }
        }
        if module
            .table_section()
            .is_some_and(|s| s.entries().iter().any(|t| t.limits().initial() > 8192))
        {
            return Err("table limit exceeded".into());
        }
        if module.code_section().is_some_and(|s| {
            s.bodies()
                .iter()
                .any(|b| b.locals().iter().map(|l| u64::from(l.count())).sum::<u64>() > 8192)
        }) {
            return Err("local limit exceeded".into());
        }
        // Validate indices before adding the private meter and again after instrumentation.
        Module::from_parity_wasm_module(module.clone()).map_err(|e| e.to_string())?;
        let mut metered = gas_metering::inject(
            module,
            host_function::Injector::new("loomgit", "fuel"),
            &ConstantCostRules::default(),
        )
        .map_err(|_| "fuel instrumentation failed")?;
        limit_growth(&mut metered)?;
        Module::from_parity_wasm_module(metered)
            .map(Self)
            .map_err(|e| e.to_string())
    }

    pub fn invoke(&self, export: &str, input: &Value, fuel: u64) -> Result<Value, String> {
        let bytes = serde_json::to_vec(input).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_IO {
            return Err("插件输入超出上限。".into());
        }
        let resolver = Meter {
            fuel: 0,
            fault: None,
        };
        let imports = ImportsBuilder::new().with_resolver("loomgit", &resolver);
        let pre = ModuleInstance::new(&self.0, &imports).map_err(|e| e.to_string())?;
        let mut meter = Meter { fuel, fault: None };
        let instance = pre.run_start(&mut meter).map_err(|e| {
            meter
                .fault
                .map(str::to_owned)
                .unwrap_or_else(|| e.to_string())
        })?;
        let memory = instance
            .export_by_name("memory")
            .and_then(|e| e.as_memory().cloned())
            .ok_or("missing guest memory")?;
        let len = RuntimeValue::I32(bytes.len() as i32);
        let addr = instance
            .invoke_export("alloc", &[len], &mut meter)
            .map_err(|e| {
                meter
                    .fault
                    .map(str::to_owned)
                    .unwrap_or_else(|| e.to_string())
            })?;
        let Some(RuntimeValue::I32(ptr)) = addr else {
            return Err("invalid alloc output".into());
        };
        memory.set(ptr as u32, &bytes).map_err(|e| e.to_string())?;
        let result = instance
            .invoke_export(export, &[RuntimeValue::I32(ptr), len], &mut meter)
            .map_err(|e| {
                meter
                    .fault
                    .map(str::to_owned)
                    .unwrap_or_else(|| e.to_string())
            })?;
        let Some(RuntimeValue::I64(packed)) = result else {
            return Err("invalid plugin output".into());
        };
        let len = packed as u32 as usize;
        if len > MAX_IO {
            return Err("插件输出超出上限。".into());
        }
        let mut data = vec![0; len];
        memory
            .get_into((packed as u64 >> 32) as u32, &mut data)
            .map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        if let Some(error) = value.get("error").and_then(Value::as_str) {
            return Err(error.into());
        }
        Ok(value)
    }
}
