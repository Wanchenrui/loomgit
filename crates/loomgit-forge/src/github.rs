use super::*;
use local::{checks, clean_log, suggestion};
use std::collections::{BTreeMap, BTreeSet};

const THREAD_FIELDS: &str = "id databaseId body author{login} commit{oid}";
fn threads(c: &Client, id: u64) -> Result<Vec<Value>> {
    let (owner, name) = c
        .project
        .split_once('/')
        .ok_or("Expected owner/repository")?;
    let query="query($owner:String!,$name:String!,$id:Int!,$cursor:String){ repository(owner:$owner,name:$name){ pullRequest(number:$id){ reviewThreads(first:100,after:$cursor){pageInfo{hasNextPage endCursor} nodes{id isResolved isOutdated path line startLine diffSide comments(first:100){pageInfo{hasNextPage endCursor} nodes{FIELDS}}}}}}}".replace("FIELDS",THREAD_FIELDS);
    let mut cursor = Value::Null;
    let mut all = vec![];
    loop {
        let val = c.graphql(
            &query,
            json!({"owner":owner,"name":name,"id":id,"cursor":cursor}),
        )?;
        let page = &val["repository"]["pullRequest"]["reviewThreads"];
        for t in list(&page["nodes"]) {
            let mut more = t["comments"].clone();
            let mut notes = vec![];
            loop {
                for n in list(&more["nodes"]) {
                    let body = n["body"].as_str().unwrap_or("");
                    notes.push(json!({"id":n["databaseId"],"nodeId":n["id"],"author":n["author"]["login"],"body":body,"path":t["path"],"line":t["line"],"startLine":t["startLine"],"sha":n["commit"]["oid"],"suggestion":if t["diffSide"]=="RIGHT" && t["isOutdated"]==false {suggestion(body)}else{None}}));
                }
                if more["pageInfo"]["hasNextPage"] != true {
                    break;
                }
                let next = field(&more["pageInfo"], "endCursor")?;
                let q="query($id:ID!,$next:String!){node(id:$id){... on PullRequestReviewThread{comments(first:100,after:$next){pageInfo{hasNextPage endCursor} nodes{FIELDS}}}}}".replace("FIELDS",THREAD_FIELDS);
                let data = c.graphql(&q, json!({"id":t["id"],"next":next}))?;
                more = data["node"]["comments"].clone();
            }
            all.push(
                json!({"id":t["id"],"resolvable":true,"resolved":t["isResolved"],"notes":notes}),
            );
        }
        if page["pageInfo"]["hasNextPage"] != true {
            break;
        }
        let next = field(&page["pageInfo"], "endCursor")?;
        if cursor == next {
            return Err("Repeated GitHub GraphQL cursor".into());
        }
        cursor = json!(next);
    }
    Ok(all)
}

fn policy(c: &Client, base: &str) -> Result<Value> {
    let branch = encode(base);
    let classic = c.maybe(&format!("/branches/{branch}/protection"))?;
    let rules = c.maybe(&format!("/rules/branches/{branch}"))?;
    let mut count = classic["required_pull_request_reviews"]["required_approving_review_count"]
        .as_u64()
        .unwrap_or(0);
    let mut contexts = BTreeSet::new();
    let mut linear = classic["required_linear_history"]["enabled"] == true;
    let mut signed = classic["required_signatures"]["enabled"] == true;
    let mut resolve = classic["required_conversation_resolution"]["enabled"] == true;
    let mut needs_pr = classic["required_pull_request_reviews"].is_object();
    for check in list(&classic["required_status_checks"]["contexts"]).filter_map(|v| v.as_str()) {
        contexts.insert(check.to_owned());
    }
    for rule in list(&rules) {
        let params = &rule["parameters"];
        match rule["type"].as_str() {
            Some("pull_request") => {
                needs_pr = true;
                count = count.max(
                    params["required_approving_review_count"]
                        .as_u64()
                        .unwrap_or(0),
                );
                resolve |= params["required_review_thread_resolution"] == true;
            }
            Some("required_linear_history") => linear = true,
            Some("required_signatures") => signed = true,
            Some("required_status_checks") => {
                for check in list(&params["required_status_checks"]) {
                    if let Some(context) = check["context"].as_str() {
                        contexts.insert(context.into());
                    }
                }
            }
            _ => (),
        }
    }
    Ok(
        json!({"requiredApprovals":count,"contexts":contexts,"linear":linear,"signed":signed,"resolve":resolve,"requiresRequest":needs_pr,"rulesets":rules}),
    )
}
fn approvals(c: &Client, path: &str, required: u64) -> Result<Value> {
    let reviews = c.check_pages(&format!("{path}/reviews"), None)?;
    let mut by_user = BTreeMap::new();
    for review in reviews {
        if let (Some(login), Some(state)) =
            (review["user"]["login"].as_str(), review["state"].as_str())
        {
            if matches!(state, "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED") {
                by_user.insert(login.to_string(), state.to_string());
            }
        }
    }
    let users: Vec<_> = by_user
        .iter()
        .filter(|(_, s)| s.as_str() == "APPROVED")
        .map(|(u, _)| u)
        .collect();
    Ok(
        json!({"required":required,"remaining":required.saturating_sub(users.len() as u64),"approvedBy":users,"rules":[],"changesRequested":by_user.values().any(|s|s=="CHANGES_REQUESTED")}),
    )
}
fn preflight(c: &Client, p: &Value) -> Result<Value> {
    let mut rows = vec![];
    let Some(id) = p["id"].as_u64() else {
        let rule = policy(c, field(p, "branch")?)?;
        rows.push(
            json!({"name":"Branch protection","ok":rule["requiresRequest"]!=true,"detail":rule}),
        );
        return Ok(checks(rows, c));
    };
    let path = c.req_path(id);
    let pr = c.get(&path)?;
    let head = field(&pr["head"], "sha")?;
    if let Some(expected) = p["sha"].as_str() {
        rows.push(json!({"name":"Reviewed SHA","ok":head==expected,"detail":head}));
    }
    let rule = policy(c, field(&pr["base"], "ref")?)?;
    let reviews = approvals(c, &path, rule["requiredApprovals"].as_u64().unwrap_or(0))?;
    rows.push(json!({"name":"Reviews","ok":reviews["remaining"]==0 && reviews["changesRequested"]==false,"detail":reviews}));
    if rule["resolve"] == true {
        let unresolved = threads(c, id)?
            .iter()
            .filter(|t| t["resolved"] != true)
            .count();
        rows.push(json!({"name":"Review threads","ok":unresolved==0,"detail":unresolved}));
    }
    if list(&rule["contexts"]).next().is_some() {
        let runs = c.check_pages(
            &format!("/commits/{head}/check-runs?filter=latest"),
            Some("check_runs"),
        )?;
        let statuses = c.check_pages(&format!("/commits/{head}/statuses"), None)?;
        for context in list(&rule["contexts"]) {
            let matching: Vec<_> = runs.iter().filter(|r| r["name"] == *context).collect();
            let status = statuses.iter().find(|r| r["context"] == *context);
            let ok = (!matching.is_empty() || status.is_some())
                && matching.iter().all(|r| {
                    matches!(
                        r["conclusion"].as_str(),
                        Some("success" | "skipped" | "neutral")
                    )
                })
                && status.is_none_or(|s| s["state"] == "success");
            rows.push(json!({"name":context,"ok":ok,"detail":"Required status check"}));
        }
    }
    if rule["linear"] == true {
        rows.push(json!({"name":"Linear history","ok":p["method"].as_str().is_none_or(|m|m!="merge"),"detail":"squash / rebase"}));
    }
    if rule["signed"] == true {
        let commits = c.check_pages(&format!("{path}/commits"), None)?;
        let signed = !commits.is_empty()
            && pr["commits"]
                .as_u64()
                .is_none_or(|n| n == commits.len() as u64)
            && commits
                .iter()
                .all(|v| v["commit"]["verification"]["verified"] == true);
        rows.push(json!({"name":"Signed commits","ok":signed,"detail":commits.len()}));
    }
    rows.push(json!({"name":"Mergeability","ok":pr["mergeable"]!=false && pr["draft"]!=true && pr["state"]=="open","detail":pr["mergeable_state"]}));
    Ok(checks(rows, c))
}
fn inspect(c: &Client, id: u64) -> Result<Value> {
    let path = c.req_path(id);
    let pr = c.get(&path)?;
    let files = c
        .pages(&format!("{path}/files"), None)?
        .into_iter()
        .map(|v| json!({"path":v["filename"],"oldPath":v["previous_filename"],"patch":v["patch"]}))
        .collect::<Vec<_>>();
    let threads = threads(c, id)?;
    let rule = policy(c, field(&pr["base"], "ref")?)?;
    let approvals = approvals(c, &path, rule["requiredApprovals"].as_u64().unwrap_or(0))?;
    Ok(
        json!({"request":c.summary(&pr),"files":files,"blockingDiscussionsResolved":threads.iter().all(|t|t["resolved"]==true),"threads":threads,"approvals":approvals}),
    )
}
fn device(c: &Client, p: &Value, start: bool) -> Result<Value> {
    let client = field(p, "clientId")?;
    let (api, body) = if start {
        (
            "device/code",
            json!({"client_id":client,"scope":"repo read:user"}),
        )
    } else {
        (
            "oauth/access_token",
            json!({"client_id":client,"device_code":field(p,"deviceCode")?,"grant_type":"urn:ietf:params:oauth:grant-type:device_code"}),
        )
    };
    let response = transport::request(
        c.cwd,
        &c.tls,
        &format!("{}/login/{api}", c.origin),
        "POST",
        Some(&body),
        "",
    )?
    .checked("")?
    .json()?;
    if let Some(err) = response["error"].as_str() {
        if matches!(err, "authorization_pending" | "slow_down") {
            return Ok(
                json!({"authenticated":false,"pending":true,"interval":response["interval"],"slowDown":err=="slow_down"}),
            );
        }
        return Err(format!("GitHub Device Flow: {}", redact(err, "")));
    }
    if start {
        return Ok(
            json!({"deviceCode":field(&response,"device_code")?,"userCode":field(&response,"user_code")?,"verificationUri":field(&response,"verification_uri")?,"interval":response["interval"],"expiresIn":response["expires_in"]}),
        );
    }
    credentials::store(
        &c.credential,
        &c.scope,
        &c.tls.trust,
        field(&response, "access_token")?,
    )?;
    Ok(json!({"authenticated":true,"pending":false}))
}
fn pipelines(c: &Client, id: u64) -> Result<Value> {
    let pr = c.get(&c.req_path(id))?;
    let head = field(&pr["head"], "sha")?;
    let mut result = vec![];
    for run in c.pages(
        &format!("/actions/runs?head_sha={}", encode(head)),
        Some("workflow_runs"),
    )? {
        let number = ident(&run, "id")?;
        let jobs=c.pages(&format!("/actions/runs/{number}/jobs"),Some("jobs"))?.into_iter().map(|j|json!({"id":j["id"],"name":j["name"],"status":j["conclusion"].as_str().or(j["status"].as_str()),"steps":j["steps"]})).collect::<Vec<_>>();
        result.push(json!({"id":number,"name":run["name"],"status":run["conclusion"].as_str().or(run["status"].as_str()),"stages":[{"name":run["name"],"jobs":jobs}]}));
    }
    let runs = c.pages(&format!("/commits/{head}/check-runs"), Some("check_runs"))?;
    Ok(json!({"pipelines":result,"checks":runs}))
}
pub(super) fn call(c: &Client, method: &str, p: &Value) -> Result<Value> {
    match method {
        "forge.authStart" | "forge.authPoll" => device(c, p, method == "forge.authStart"),
        "forge.inspectRequest" => inspect(c, ident(p, "id")?),
        "forge.pipelines" => pipelines(c, ident(p, "id")?),
        "forge.preflight" => preflight(c, p),
        "forge.mergeRequest" => {
            sha(p)?;
            let method = p["method"].as_str().unwrap_or("merge");
            if !matches!(method, "merge" | "squash" | "rebase") {
                return Err("Invalid merge method".into());
            }
            let mut params = p.clone();
            params["method"] = json!(method);
            let gate = preflight(c, &params)?;
            if gate["allowed"] != true {
                return Err(format!("Merge blocked: {}", gate["checks"]));
            }
            c.rest(
                "PUT",
                &format!("{}/merge", c.req_path(ident(p, "id")?)),
                Some(&json!({"sha":p["sha"],"merge_method":method})),
            )
        }
        "forge.comment" => {
            let id = ident(p, "id")?;
            let path = c.req_path(id);
            let body = field(p, "body")?;
            if let Some(thread) = p["thread"].as_str() {
                let data=c.graphql("mutation($id:ID!,$body:String!){addPullRequestReviewThreadReply(input:{pullRequestReviewThreadId:$id,body:$body}){comment{id}}}",json!({"id":thread,"body":body}))?;
                return Ok(data);
            }
            if let Some(file) = p["path"].as_str() {
                let (number, side) = if let Ok(line) = ident(p, "line") {
                    (line, "RIGHT")
                } else {
                    (ident(p, "oldLine")?, "LEFT")
                };
                let mut data =
                    json!({"body":body,"path":file,"line":number,"side":side,"commit_id":sha(p)?});
                if let Ok(start) = ident(p, "startLine") {
                    if start < number {
                        data["start_line"] = json!(start);
                        data["start_side"] = json!(side);
                    }
                }
                c.rest("POST", &format!("{path}/comments"), Some(&data))
            } else {
                c.rest(
                    "POST",
                    &format!("/issues/{id}/comments"),
                    Some(&json!({"body":body})),
                )
            }
        }
        "forge.review" => {
            let event = field(p, "event")?;
            if !matches!(event, "APPROVE" | "REQUEST_CHANGES" | "COMMENT") {
                return Err("Invalid review event".into());
            }
            let mut body = json!({"event":event,"body":p["body"].as_str().unwrap_or("")});
            if p["sha"].is_string() {
                body["commit_id"] = json!(sha(p)?);
            }
            c.rest(
                "POST",
                &format!("{}/reviews", c.req_path(ident(p, "id")?)),
                Some(&body),
            )
        }
        "forge.resolveThread" => {
            let cmd = if p["resolved"].as_bool().ok_or("Missing resolved")? {
                "resolveReviewThread"
            } else {
                "unresolveReviewThread"
            };
            c.graphql(
                &format!(
                    "mutation($id:ID!){{{cmd}(input:{{threadId:$id}}){{thread{{id isResolved}}}}}}"
                ),
                json!({"id":field(p,"thread")?}),
            )
        }
        "forge.retryJob" => c.rest(
            "POST",
            &format!("/actions/jobs/{}/rerun", ident(p, "job")?),
            None,
        ),
        "forge.jobLog" => {
            let mut r = c.raw(
                &format!("{}/actions/jobs/{}/logs", c.repo_api, ident(p, "job")?),
                "GET",
                None,
            )?;
            if (300..400).contains(&r.status) {
                if !r.redirect.starts_with("https://")
                    || r.redirect
                        .split('/')
                        .nth(2)
                        .is_none_or(|s| s.is_empty() || s.contains('@'))
                {
                    return Err("Invalid HTTPS log redirect".into());
                }
                r = transport::request(c.cwd, &c.tls, &r.redirect, "GET", None, "")?;
            }
            Ok(json!({"log":clean_log(&r.checked(&c.token)?.body)}))
        }
        _ => Err("Method is unavailable for GitHub".into()),
    }
}
