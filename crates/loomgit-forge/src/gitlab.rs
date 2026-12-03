use super::*;
use local::{checks, clean_log, suggestion};

fn approvals(c: &Client, path: &str) -> Result<Value> {
    let summary = c.get(&format!("{path}/approvals"))?;
    // CE returns approved_by without rule counts. Detailed approval rules
    // are available only on instances advertising those EE requirements.
    let rules = if summary["has_approval_rules"] == true
        || summary["approvals_required"].as_u64().unwrap_or(0) > 0
    {
        c.maybe(&format!("{path}/approval_state"))?
    } else {
        Value::Null
    };
    let mut required = summary["approvals_required"].as_u64().unwrap_or(0);
    let mut remaining = summary["approvals_left"].as_u64().unwrap_or(0);
    let mut entries = vec![];
    for rule in list(&rules["rules"]) {
        let need = rule["approvals_required"].as_u64().unwrap_or(0);
        let left = if rule["approved"] == true {
            0
        } else {
            need.saturating_sub(list(&rule["approved_by"]).count() as u64)
        };
        required = required.max(need);
        remaining = remaining.max(left);
        entries.push(json!({"name":rule["name"],"required":need,"remaining":left}));
    }
    Ok(
        json!({"required":required,"remaining":remaining,"rules":entries,"approvedBy":list(&summary["approved_by"]).map(|u|&u["user"]["username"]).collect::<Vec<_>>()}),
    )
}
fn inspect(c: &Client, id: u64) -> Result<Value> {
    let path = c.req_path(id);
    let mr = c.get(&path)?;
    let threads = c.pages(&format!("{path}/discussions"), None)?;
    let threads:Vec<_>=threads.iter().map(|d|{
        let notes:Vec<_>=list(&d["notes"]).map(|n|{
            let pos=&n["position"];let body=n["body"].as_str().unwrap_or("");
            let line=pos["new_line"].as_u64();
            let bounds=body.lines().find_map(|line|line.trim().strip_prefix("```suggestion:-")).and_then(|s|s.split_once('+')).and_then(|(a,b)|Some((a.parse::<u64>().ok()?,b.parse::<u64>().ok()?)));
            let (start,end)=if let(Some(line),Some((a,b)))=(line,bounds){(line.checked_sub(a),line.checked_add(b))}else{(line,line)};
            json!({"id":n["id"],"author":n["author"]["username"],"body":body,"path":pos["new_path"],"line":end,"startLine":start,"oldLine":pos["old_line"],"sha":pos["head_sha"],"suggestion":if line.is_some(){suggestion(body)}else{None}})
        }).collect();
        json!({"id":d["id"],"resolvable":list(&d["notes"]).any(|n|n["resolvable"]==true),"resolved":list(&d["notes"]).filter(|n|n["resolvable"]==true).all(|n|n["resolved"]==true),"notes":notes})
    }).collect();
    let files = c
        .pages(&format!("{path}/diffs"), None)?
        .into_iter()
        .map(|f| json!({"path":f["new_path"],"oldPath":f["old_path"],"patch":f["diff"]}))
        .collect::<Vec<_>>();
    Ok(
        json!({"request":c.summary(&mr),"threads":threads,"files":files,"approvals":approvals(c,&path)?,"blockingDiscussionsResolved":mr["blocking_discussions_resolved"],"diffRefs":mr["diff_refs"]}),
    )
}
fn preflight(c: &Client, p: &Value) -> Result<Value> {
    let mut rows = vec![];
    if let Ok(id) = ident(p, "id") {
        let path = c.req_path(id);
        let mr = c.get(&path)?;
        let approval = approvals(c, &path)?;
        rows.push(json!({"name":"Approvals","ok":approval["remaining"]==0,"detail":approval}));
        rows.push(json!({"name":"Discussions","ok":mr["blocking_discussions_resolved"]!=false,"detail":mr["blocking_discussions_resolved"]}));
        if let Some(expected) = p["sha"].as_str() {
            rows.push(json!({"name":"Reviewed SHA","ok":mr["sha"]==expected,"detail":mr["sha"]}));
        }
        if let Some(status) = mr["detailed_merge_status"].as_str() {
            rows.push(json!({"name":"Merge status","ok":status=="mergeable" || (p["auto"]==true && matches!(status,"ci_still_running"|"ci_must_pass")),"detail":status}));
        }
    } else {
        let branch = field(p, "branch")?;
        let rule = c.maybe(&format!("/protected_branches/{}", encode(branch)))?;
        let info = c.get(&format!("/repository/branches/{}", encode(branch)))?;
        rows.push(json!({"name":"Protected branch","ok":info["protected"]!=true||info["can_push"]==true,"detail":{"branch":branch,"protection":rule}}));
    }
    Ok(checks(rows, c))
}
fn pipelines(c: &Client, id: u64) -> Result<Value> {
    let mut result = vec![];
    for run in c.pages(&format!("{}/pipelines", c.req_path(id)), None)? {
        let pipeline = ident(&run, "id")?;
        let jobs = c.pages(&format!("/pipelines/{pipeline}/jobs"), None)?;
        let mut stages: Vec<Value> = vec![];
        let mut jobs: Vec<_> = jobs.into_iter().collect();
        jobs.sort_by_key(|j| j["id"].as_u64());
        for job in jobs {
            let stage = job["stage"].as_str().unwrap_or("jobs");
            let index = stages
                .iter()
                .position(|s| s["name"] == stage)
                .unwrap_or_else(|| {
                    stages.push(json!({"name":stage,"jobs":[]}));
                    stages.len() - 1
                });
            stages[index]["jobs"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":job["id"],"name":job["name"],"status":job["status"]}));
        }
        result
            .push(json!({"id":pipeline,"name":run["ref"],"status":run["status"],"stages":stages}));
    }
    Ok(json!({"pipelines":result}))
}
pub(super) fn call(c: &Client, method: &str, p: &Value) -> Result<Value> {
    match method {
        "forge.inspectRequest" => inspect(c, ident(p, "id")?),
        "forge.preflight" => preflight(c, p),
        "forge.pipelines" => pipelines(c, ident(p, "id")?),
        "forge.runJob" | "forge.retryJob" => {
            let action = if method == "forge.runJob" {
                "play"
            } else {
                "retry"
            };
            c.rest(
                "POST",
                &format!("/jobs/{}/{action}", ident(p, "job")?),
                None,
            )
        }
        "forge.jobLog" => {
            let r = c
                .raw(
                    &format!("{}/jobs/{}/trace", c.repo_api, ident(p, "job")?),
                    "GET",
                    None,
                )?
                .checked(&c.token)?;
            Ok(json!({"log":clean_log(&r.body)}))
        }
        "forge.mergeRequest" => {
            sha(p)?;
            let id = ident(p, "id")?;
            let gate = preflight(c, p)?;
            if gate["allowed"] != true {
                return Err(format!("Merge blocked: {}", gate["checks"]));
            }
            let mut body =
                json!({"sha":p["sha"],"squash":p["method"]=="squash"||p["squash"]==true});
            if p["auto"] == true {
                body["auto_merge"] = json!(true);
            }
            c.rest("PUT", &format!("{}/merge", c.req_path(id)), Some(&body))
        }
        "forge.comment" => {
            let path = c.req_path(ident(p, "id")?);
            let mut body = json!({"body":field(p,"body")?});
            if let Some(thread) = p["thread"].as_str() {
                return c.rest(
                    "POST",
                    &format!("{path}/discussions/{}/notes", encode(thread)),
                    Some(&body),
                );
            }
            if let Some(file) = p["path"].as_str() {
                let mr = c.get(&path)?;
                let r = &mr["diff_refs"];
                for key in ["base_sha", "start_sha", "head_sha"] {
                    field(r, key)?;
                }
                if p["sha"].as_str().is_some_and(|s| r["head_sha"] != s) {
                    return Err("Review position is stale".into());
                }
                let mut pos = json!({"position_type":"text","base_sha":r["base_sha"],"start_sha":r["start_sha"],"head_sha":r["head_sha"],"new_path":file,"old_path":p["oldPath"].as_str().unwrap_or(file)});
                if let Ok(line) = ident(p, "line") {
                    pos["new_line"] = json!(line);
                }
                if let Ok(line) = ident(p, "oldLine") {
                    pos["old_line"] = json!(line);
                }
                if pos["new_line"].is_null() && pos["old_line"].is_null() {
                    return Err("Missing diff position".into());
                }
                body["position"] = pos;
            }
            c.rest("POST", &format!("{path}/discussions"), Some(&body))
        }
        "forge.resolveThread" => c.rest(
            "PUT",
            &format!(
                "{}/discussions/{}",
                c.req_path(ident(p, "id")?),
                encode(field(p, "thread")?)
            ),
            Some(&json!({"resolved":p["resolved"].as_bool().ok_or("Missing resolved")?})),
        ),
        "forge.review" => {
            let path = c.req_path(ident(p, "id")?);
            match field(p, "event")? {
                "APPROVE" => c.rest(
                    "POST",
                    &format!("{path}/approve"),
                    Some(&json!({"sha":sha(p)?})),
                ),
                "COMMENT" => c.rest(
                    "POST",
                    &format!("{path}/notes"),
                    Some(&json!({"body":field(p,"body")?})),
                ),
                _ => Err("Use a blocking discussion to request changes on GitLab".into()),
            }
        }
        _ => Err("Method is unavailable for GitLab".into()),
    }
}
