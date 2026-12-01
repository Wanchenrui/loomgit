use gix::bstr::ByteSlice;
use gix::url::Scheme;
use regex::Regex;
use std::sync::LazyLock;

static SCP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-zA-Z0-9_.-]+@[a-zA-Z0-9.-]+:\S+$").expect("valid SCP pattern")
});

/// Validate an address entered by the user, preserving its spelling for Git.
pub fn validate_url(value: &str) -> Result<&str, &'static str> {
    let input = value.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if !input.starts_with('-') && SCP.is_match(input) {
        return Ok(input);
    }
    const FORMAT: &str = "远程地址格式无效，请输入 HTTPS 或 SSH Git 地址。";
    const PATH: &str = "请输入包含仓库路径的 HTTPS 或 SSH 地址。";
    const AUTH: &str = "请使用不含密码、查询参数的仓库地址；访问令牌可单独填写。";

    // gix handles Git addresses. Split URL components before parsing so escaped
    // delimiters remain literal repository-path bytes.
    let (without_fragment, fragment) = input.split_once('#').unwrap_or((input, ""));
    let (base, query) = without_fragment
        .split_once('?')
        .unwrap_or((without_fragment, ""));
    let (scheme, rest) = base.split_once("://").ok_or(FORMAT)?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("ssh") {
        return Err(PATH);
    }
    let (authority, path) = rest.split_once('/').ok_or(PATH)?;
    if path.is_empty() || authority.is_empty() {
        return Err(PATH);
    }
    // Only escape path spaces for inspection. Git receives the original input.
    let parsed = format!("{scheme}://{authority}/{}", path.replace(' ', "%20"));
    let url = gix::url::parse(parsed.as_bytes().as_bstr()).map_err(|_| FORMAT)?;
    if url.host().is_none() {
        return Err(PATH);
    }
    let host_port = authority.rsplit('@').next().unwrap_or("");
    if let Some(suffix) = host_port.strip_prefix('[') {
        let (ip, tail) = suffix.split_once(']').ok_or(FORMAT)?;
        if ip.parse::<std::net::Ipv6Addr>().is_err() || !valid_port(tail) {
            return Err(FORMAT);
        }
    } else if let Some((_, port)) = host_port.split_once(':') {
        if !valid_port(&format!(":{port}")) {
            return Err(FORMAT);
        }
    }
    if url.password().is_some()
        || (url.scheme == Scheme::Https && url.user().is_some())
        || !query.is_empty()
        || !fragment.is_empty()
    {
        return Err(AUTH);
    }
    Ok(input)
}

fn valid_port(tail: &str) -> bool {
    tail.is_empty()
        || tail == ":"
        || tail.strip_prefix(':').is_some_and(|port| {
            port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_public_https_ssh_and_scp_addresses() {
        for address in [
            "https://example.invalid/team/repo.git",
            "ssh://git@example.invalid/team/repo.git",
            "ssh://git@[::1]:2222/team/repo.git",
            "git@example.invalid:team/repo.git",
            "git@example.invalid:team/branch#name",
            "https://example.invalid/team/内网 仓库.git",
            "https://example.invalid/team/%23hash%3Fname.git",
        ] {
            assert_eq!(validate_url(&format!("  {address}  ")), Ok(address));
        }
    }

    #[test]
    fn rejects_embedded_credentials_queries_fragments_and_missing_paths() {
        for address in [
            "https://alice:secret@example.invalid/team/repo.git",
            "https://token@example.invalid/team/repo.git",
            "ssh://git:secret@example.invalid/team/repo.git",
            "https://example.invalid/repo?token=secret",
            "ssh://git@example.invalid/repo#ref",
            "git@example.invalid:",
            "-user@example.invalid:repo",
            "http://example.invalid/repo",
            "file:///local/repo",
            "https://example.invalid/",
            "ssh://git@example.invalid",
            "https://example.invalid:oops/repo",
            "https://[invalid]/repo",
        ] {
            assert!(validate_url(address).is_err(), "accepted {address}");
        }
    }
}
