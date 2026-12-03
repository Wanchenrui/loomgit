"""Size experiment. Keep the manifest, guest bytes, ABI and normalization while removing wasmi."""
import difflib
import json
import subprocess
import sys
from pathlib import Path

source = "crates/loomgit-plugin-host/src/sandbox.rs"
original = subprocess.check_output(["git","show",f"HEAD:{source}"]).decode()
stub = """use serde_json::Value;
pub(crate) const MEMORY:usize=16*1024*1024;
pub(crate) struct Sandbox;
impl Sandbox {
    pub fn compile(bytes:&[u8])->Result<Self,String>{
        if std::hint::black_box(bytes).is_empty(){Err(String::new())}else{Ok(Self)}
    }
    pub fn invoke(&self, export:&str,input:&Value,fuel:u64)->Result<Value,String>{
        if std::hint::black_box((export,fuel)).1>0 {Ok(std::hint::black_box(input).clone())}else{Err(String::new())}
    }
}
"""
diff = "".join(difflib.unified_diff(original.splitlines(True),stub.splitlines(True),
                                    fromfile=f"a/{source}",tofile=f"b/{source}")).encode()
subprocess.run(["git","apply","--check","-"],input=diff,check=True)
subprocess.run(["git","apply","-"],input=diff,check=True)
try:
    subprocess.run(["git","apply","--reverse","--check","-"],input=diff,check=True)
    subprocess.run(["cargo","build","--release","--locked","-p","loomgit-daemon","--target","x86_64-unknown-linux-musl"],check=True)
    total = json.loads(Path("plugin-size.json").read_text())
    length = Path(sys.argv[1]).stat().st_size
    print(json.dumps({"catalogWithGuestButNoInterpreter":length,
                      "interpreterBytes":total["full"]["bytes"]-length,
                      "catalogAndGuestBytes":length-total["withoutPluginHost"]["bytes"]}))
finally:
    subprocess.run(["git","apply","--reverse","-"],input=diff,check=True)
