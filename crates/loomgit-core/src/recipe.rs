use crate::{assets::text, patch::work_path, repository::Result, transaction, Repository};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipes {
    #[serde(alias = "recipe")]
    recipes: Vec<Recipe>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    id: String,
    title: String,
    steps: Value,
}

impl Repository {
    pub fn recipe(&self, method: &str, p: &Value) -> Result<Value> {
        let file = work_path(self, ".loomgit/recipes.toml")?;
        if !file.try_exists().map_err(|e| e.to_string())? && method == "recipe.list" {
            return Ok(json!({"recipes":[]}));
        }
        if fs::metadata(&file).map_err(|e| e.to_string())?.len() > 262144 {
            return Err("配方文件超过 256 KiB。".into());
        }
        let data = fs::read_to_string(file).map_err(|e| e.to_string())?;
        let recipes: Recipes = basic_toml::from_str(&data).map_err(|e| e.to_string())?;
        let mut list = Vec::new();
        let mut ids = BTreeSet::new();
        let pattern = regex::Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}").unwrap();
        for mut recipe in recipes.recipes {
            if recipe.id.is_empty() || !ids.insert(recipe.id.clone()) {
                return Err("配方 ID 为空或重复。".into());
            }
            let selected = method == "recipe.preview" && recipe.id == text(p, "id")?;
            let mut names = BTreeSet::new();
            for step in recipe.steps.as_array_mut().ok_or("缺少配方步骤。")? {
                if !step.is_object() {
                    return Err("配方步骤需要操作和参数。".into());
                }
                if step.get("params").is_none() {
                    step["params"] = json!({});
                }
                for value in step["params"]
                    .as_object_mut()
                    .ok_or("配方参数无效。")?
                    .values_mut()
                {
                    if let Some(s) = value.as_str() {
                        let mut missing = false;
                        let expanded = pattern.replace_all(s, |caps: &regex::Captures| {
                            let key = caps[1].to_owned();
                            names.insert(key.clone());
                            p["args"][&key]
                                .as_str()
                                .unwrap_or_else(|| {
                                    missing = true;
                                    ""
                                })
                                .to_owned()
                        });
                        if selected {
                            if missing {
                                return Err("请填写全部配方参数。".into());
                            }
                            *value = json!(expanded);
                        }
                    }
                }
            }
            if selected {
                return transaction::preview_plan(self, &recipe.steps);
            }
            list.push(json!({"id":recipe.id,"title":recipe.title,"parameters":names}));
        }
        if method == "recipe.preview" {
            return Err("配方不存在。".into());
        }
        Ok(json!({"recipes":list}))
    }
}
