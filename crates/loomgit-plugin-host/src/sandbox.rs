use serde_json::Value;
use std::sync::OnceLock;
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimitsBuilder};

pub(crate) const MEMORY: usize = 16 * 1024 * 1024;
const MAX_IO: usize = MEMORY / 4;

#[derive(Clone)]
pub(crate) struct Sandbox {
    engine: Engine,
    module: Module,
}

impl Sandbox {
    pub fn compile(wasm: &[u8]) -> Result<Self, String> {
        static ENGINE: OnceLock<Engine> = OnceLock::new();
        let engine = ENGINE.get_or_init(|| {
            let mut config = Config::default();
            config.consume_fuel(true);
            Engine::new(&config)
        });
        let module = Module::new(engine, wasm).map_err(|e| e.to_string())?;
        if module.imports().next().is_some() {
            return Err("沙箱拒绝外部导入。".into());
        }
        Ok(Self {
            engine: engine.clone(),
            module,
        })
    }

    pub fn invoke(&self, export: &str, input: &Value, fuel: u64) -> Result<Value, String> {
        let input = serde_json::to_vec(input).map_err(|e| e.to_string())?;
        if input.len() > MAX_IO {
            return Err("插件输入超出上限。".into());
        }
        let limits = StoreLimitsBuilder::new()
            .memory_size(MEMORY)
            .memories(1)
            .tables(1)
            .table_elements(8192)
            .instances(1)
            .trap_on_grow_failure(true)
            .build();
        let mut store = Store::new(&self.engine, limits);
        store.limiter(|limits| limits);
        store.set_fuel(fuel).map_err(|e| e.to_string())?;
        let instance = Linker::new(&self.engine)
            .instantiate(&mut store, &self.module)
            .and_then(|module| module.start(&mut store))
            .map_err(|e| e.to_string())?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or("插件必须导出 memory")?;
        let alloc = instance
            .get_typed_func::<i32, i32>(&store, "alloc")
            .map_err(|e| e.to_string())?;
        let run = instance
            .get_typed_func::<(i32, i32), i64>(&store, export)
            .map_err(|e| e.to_string())?;
        let len = input.len() as i32;
        let ptr = alloc.call(&mut store, len).map_err(|e| e.to_string())?;
        memory
            .write(&mut store, ptr as u32 as usize, &input)
            .map_err(|e| e.to_string())?;
        let result = run
            .call(&mut store, (ptr, len))
            .map_err(|e| e.to_string())? as u64;
        let offset = (result >> 32) as usize;
        let len = result as u32 as usize;
        if len > MAX_IO {
            return Err("插件输出超出上限。".into());
        }
        let data = memory
            .data(&store)
            .get(offset..offset.checked_add(len).ok_or("无效插件输出")?)
            .ok_or("插件输出超出线性内存")?;
        let output: Value = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        if let Some(error) = output.get("error").and_then(Value::as_str) {
            return Err(error.to_owned());
        }
        Ok(output)
    }
}
