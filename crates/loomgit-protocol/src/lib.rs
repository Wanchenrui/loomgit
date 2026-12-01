use serde_json::{json, Value};

pub struct Request<'a> {
    pub method: &'a str,
    pub id: Option<&'a Value>,
    pub params: &'a Value,
}

#[derive(Debug)]
pub struct Error {
    pub code: i32,
    pub message: String,
}

impl Error {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn params(message: impl Into<String>) -> Self {
        Self::new(-32602, message)
    }

    pub fn response(&self, id: Option<&Value>) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "error": {"code": self.code, "message": self.message}})
    }
}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::new(-32000, message)
    }
}

pub fn request(value: &Value) -> Result<Request<'_>, Error> {
    let invalid = || Error::new(-32600, "无效的 JSON-RPC 2.0 请求。");
    if value.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(invalid());
    }
    let method = value
        .get("method")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    let id = value.get("id");
    if id.is_some_and(|v| !v.is_null() && !v.is_string() && !v.is_number()) {
        return Err(invalid());
    }
    let params = value.get("params").unwrap_or(&Value::Null);
    if value.get("params").is_some() && !params.is_object() && !params.is_array() {
        return Err(invalid());
    }
    Ok(Request { id, method, params })
}

/// Each transport uses the same envelope, including notification and batch semantics.
pub fn respond<F>(value: &Value, call: &F) -> Option<Value>
where
    F: Fn(&str, &Value) -> Result<Value, Error>,
{
    fn one<F>(value: &Value, call: &F) -> Option<Value>
    where
        F: Fn(&str, &Value) -> Result<Value, Error>,
    {
        let request = match request(value) {
            Ok(request) => request,
            Err(error) => return Some(error.response(None)),
        };
        let result = call(request.method, request.params);
        request.id.map(|id| match result {
            Ok(result) => json!({"jsonrpc":"2.0", "id":id, "result":result}),
            Err(error) => error.response(Some(id)),
        })
    }

    match value.as_array() {
        Some(batch) if batch.is_empty() => {
            Some(Error::new(-32600, "请求批次为空。").response(None))
        }
        Some(batch) => {
            let replies: Vec<_> = batch.iter().filter_map(|entry| one(entry, call)).collect();
            (!replies.is_empty()).then(|| Value::Array(replies))
        }
        None => one(value, call),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_notifications_ids_errors_and_batches() {
        let count = std::cell::Cell::new(0);
        let call = |_: &str, _: &Value| {
            count.set(count.get() + 1);
            Ok(json!(true))
        };
        let reply = respond(
            &json!([
                {"jsonrpc":"2.0","method":"test"},
                {"jsonrpc":"2.0","method":"test","id":"同步"},
                {"jsonrpc":"2.0","id":3}
            ]),
            &call,
        )
        .unwrap();
        assert_eq!(count.get(), 2);
        assert_eq!(reply[0]["id"], "同步");
        assert_eq!(reply[1]["error"]["code"], -32600);
        assert!(reply[1]["id"].is_null());
        assert_eq!(reply.as_array().unwrap().len(), 2);
        assert!(respond(&json!([{"jsonrpc":"2.0","method":"test"}]), &call).is_none());
    }
}
