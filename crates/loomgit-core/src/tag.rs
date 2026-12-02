use crate::{assets::text, repository::Result, Repository};
use serde_json::{json, Value};

impl Repository {
    pub(crate) fn tag(&self, action: &str, p: &Value) -> Result<Value> {
        if action == "list" {
            let tags = self.git(&[
                "for-each-ref",
                "--format=%(refname:strip=2)%09%(objectname)%09%(objecttype)%09%(subject)",
                "refs/tags",
            ])?;
            return Ok(json!(tags.lines().filter_map(|line| {
                let mut v = line.splitn(4, '\t');
                Some(json!({"name":v.next()?, "hash":v.next()?, "type":v.next()?, "message":v.next()?}))
            }).collect::<Vec<_>>()));
        }
        let name = text(p, "name")?;
        let reference = format!("refs/tags/{name}");
        self.git(&["check-ref-format", &reference])?;
        match action {
            "delete" => self.output_json(&["update-ref", "-d", &reference, text(p, "hash")?]),
            "create" => {
                let id = self.commit_id(
                    p["revision"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("HEAD"),
                )?;
                let mut args = vec!["tag"];
                match p["kind"].as_str().unwrap_or("lightweight") {
                    "annotated" => args.extend(["-a", "-m", text(p, "message")?]),
                    "signed" => args.extend(["-s", "-m", text(p, "message")?]),
                    "lightweight" => {}
                    _ => return Err("标签类型无效。".into()),
                }
                args.extend(["--", name, &id]);
                self.output_json(&args)
            }
            _ => Err("未知的标签操作。".into()),
        }
    }
}
