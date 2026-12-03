use crate::{assets::text, repository::Result, Repository};
use serde_json::{json, Value};

impl Repository {
    pub(crate) fn bisect(&self, action: &str, p: &Value) -> Result<Value> {
        let active = self.git_dir.join("BISECT_START").is_file();
        if action == "status" {
            if !active {
                return Ok(json!({"active":false}));
            }
            let log = self.git(&["bisect", "log"])?;
            let head = self.commit_id("HEAD")?;
            let finished = log.lines().any(|line| {
                line.starts_with("# first bad commit:") || line.starts_with("# first 'bad' commit:")
            });
            return Ok(json!({"active":true,"head":head,"log":log,"finished":finished}));
        }
        if action != "start" && !active {
            return Err("当前没有进行中的二分排障。".into());
        }
        match action {
            "start" => {
                if active {
                    return Err("请先结束当前二分排障。".into());
                }
                let state = self.state()?;
                if crate::recovery::dirty(&state) || !state["operationInProgress"].is_null() {
                    return Err("开始二分排障前，请先提交或搁置改动并完成当前操作。".into());
                }
                let bad = self.commit_id(text(p, "bad")?)?;
                let good = self.commit_id(text(p, "good")?)?;
                self.output_json(&["bisect", "start", &bad, &good, "--"])
            }
            "mark" => {
                let mark = text(p, "mark")?;
                if !matches!(mark, "good" | "bad" | "skip") {
                    return Err("二分标记无效。".into());
                }
                self.output_json(&["bisect", mark])
            }
            "reset" => self.output_json(&["bisect", "reset"]),
            "run" => {
                let command = text(p, "command")?;
                let mut args = vec!["bisect", "run", command];
                if let Some(values) = p.get("args") {
                    for value in values.as_array().ok_or("测试参数需要字符串数组。")? {
                        args.push(value.as_str().ok_or("测试参数需要字符串。")?);
                    }
                }
                self.output_json(&args)
            }
            _ => Err("未知的二分操作。".into()),
        }
    }
}
